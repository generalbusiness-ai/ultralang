//! Non-blocking Unix domain socket control plane for live running `ultralang` executables.
//!
//! Allows external tools or agents to `inspect`, `swap`, `rollback`, and `pull` source/IR
//! directly from any running standalone binary during `hotswap_poll` with ~0 overhead when idle.

use crate::{LiveRuntime, RtError};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use ultra_check::ModelCheckConfig;
use ultra_ir::{format_module, pack_module};

#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ControlReq {
    Inspect,
    Swap { packed_hex: String },
    Patch { packed_hex: String },
    Rollback,
    Pull,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ControlResp {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub epoch: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fns: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub txs: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invs: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ios: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub packed_hex: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swap_us: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub states_explored: Option<usize>,
}

impl ControlResp {
    fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(msg.into()),
            pid: None,
            epoch: None,
            hash: None,
            state: None,
            fns: None,
            txs: None,
            invs: None,
            ios: None,
            packed_hex: None,
            source: None,
            swap_us: None,
            states_explored: None,
        }
    }
}

/// Default per-process live control socket path (`/tmp/ultra-<pid>.sock`).
pub fn default_sock_path(pid: u32) -> PathBuf {
    std::env::temp_dir().join(format!("ultra-{pid}.sock"))
}

/// Resolves either a numeric PID (`12345` -> `/tmp/ultra-12345.sock`) or an explicit socket path.
pub fn resolve_target_sock(target: &str) -> PathBuf {
    if let Ok(pid) = target.parse::<u32>() {
        default_sock_path(pid)
    } else {
        PathBuf::from(target)
    }
}

pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn decode_hex(s: &str) -> Result<Vec<u8>, String> {
    if !s.len().is_multiple_of(2) {
        return Err("odd hex length".into());
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let (pairs, _) = bytes.as_chunks::<2>();
    for &[b0, b1] in pairs {
        let hi = from_hex_digit(b0)?;
        let lo = from_hex_digit(b1)?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn from_hex_digit(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(format!("invalid hex byte `{b}`")),
    }
}

#[cfg(unix)]
pub struct ControlSocket {
    path: PathBuf,
    listener: UnixListener,
}

#[cfg(unix)]
impl ControlSocket {
    pub fn bind(path: &Path) -> Result<Self, RtError> {
        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
        let listener = UnixListener::bind(path)
            .map_err(|e| RtError::Io(format!("bind control socket `{}`: {e}", path.display())))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| RtError::Io(format!("set_nonblocking control socket: {e}")))?;
        Ok(Self {
            path: path.to_path_buf(),
            listener,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Drains any pending client requests without blocking. Returns true if a swap/rollback happened.
    pub fn poll(&self, rt: &mut LiveRuntime) -> bool {
        let mut swapped = false;
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if handle_client(stream, rt) {
                        swapped = true;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
        swapped
    }
}

#[cfg(unix)]
impl Drop for ControlSocket {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(unix)]
fn handle_client(stream: UnixStream, rt: &mut LiveRuntime) -> bool {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
        return false;
    }

    let mut swapped = false;
    let resp = match serde_json::from_str::<ControlReq>(line.trim()) {
        Ok(ControlReq::Inspect) => {
            let m = rt.active_module();
            ControlResp {
                ok: true,
                error: None,
                pid: Some(std::process::id()),
                epoch: Some(rt.epoch()),
                hash: Some(rt.active_hash().to_string()),
                state: rt.state_summary(),
                fns: Some(m.fns.len()),
                txs: Some(m.txs.len()),
                invs: Some(m.invs.len()),
                ios: Some(m.ios.len()),
                packed_hex: None,
                source: None,
                swap_us: None,
                states_explored: None,
            }
        }
        Ok(ControlReq::Swap { packed_hex }) => match decode_hex(&packed_hex) {
            Ok(bytes) => match rt.hotswap_bytes(&bytes, ModelCheckConfig::default()) {
                Ok(rep) => {
                    swapped = true;
                    eprintln!(
                        "[ultra live-swap] OK epoch={} {} -> {} (mc:{} states, {}us)",
                        rep.epoch,
                        rep.prev_hash.as_deref().unwrap_or("none"),
                        rep.new_hash,
                        rep.model_check.states_explored,
                        rep.total_us
                    );
                    ControlResp {
                        ok: true,
                        error: None,
                        pid: Some(std::process::id()),
                        epoch: Some(rep.epoch),
                        hash: Some(rep.new_hash),
                        state: rt.state_summary(),
                        fns: None,
                        txs: None,
                        invs: None,
                        ios: None,
                        packed_hex: None,
                        source: None,
                        swap_us: Some(rep.total_us),
                        states_explored: Some(rep.model_check.states_explored),
                    }
                }
                Err(e) => {
                    eprintln!("[ultra live-swap] REJECTED (kept epoch {}): {e}", rt.epoch());
                    ControlResp::err(e.to_string())
                }
            },
            Err(e) => ControlResp::err(format!("invalid packed_hex: {e}")),
        },
        Ok(ControlReq::Patch { packed_hex }) => match decode_hex(&packed_hex) {
            Ok(bytes) => match rt.patch_bytes(&bytes, ModelCheckConfig::default()) {
                Ok(rep) => {
                    swapped = true;
                    eprintln!(
                        "[ultra live-patch] OK epoch={} {} -> {} (mc:{} states, {}us)",
                        rep.epoch,
                        rep.prev_hash.as_deref().unwrap_or("none"),
                        rep.new_hash,
                        rep.model_check.states_explored,
                        rep.total_us
                    );
                    ControlResp {
                        ok: true,
                        error: None,
                        pid: Some(std::process::id()),
                        epoch: Some(rep.epoch),
                        hash: Some(rep.new_hash),
                        state: rt.state_summary(),
                        fns: None,
                        txs: None,
                        invs: None,
                        ios: None,
                        packed_hex: None,
                        source: None,
                        swap_us: Some(rep.total_us),
                        states_explored: Some(rep.model_check.states_explored),
                    }
                }
                Err(e) => {
                    eprintln!(
                        "[ultra live-patch] REJECTED (kept epoch {}): {e}",
                        rt.epoch()
                    );
                    ControlResp::err(e.to_string())
                }
            },
            Err(e) => ControlResp::err(format!("invalid packed_hex: {e}")),
        },
        Ok(ControlReq::Rollback) => match rt.rollback() {
            Ok(rep) => {
                swapped = true;
                eprintln!(
                    "[ultra live-rollback] OK epoch={} {} -> {}",
                    rep.epoch, rep.from_hash, rep.restored_hash
                );
                ControlResp {
                    ok: true,
                    error: None,
                    pid: Some(std::process::id()),
                    epoch: Some(rep.epoch),
                    hash: Some(rep.restored_hash),
                    state: rt.state_summary(),
                    fns: None,
                    txs: None,
                    invs: None,
                    ios: None,
                    packed_hex: None,
                    source: None,
                    swap_us: None,
                    states_explored: None,
                }
            }
            Err(e) => ControlResp::err(e.to_string()),
        },
        Ok(ControlReq::Pull) => {
            let m = rt.active_module();
            match pack_module(m) {
                Ok(packed) => ControlResp {
                    ok: true,
                    error: None,
                    pid: Some(std::process::id()),
                    epoch: Some(rt.epoch()),
                    hash: Some(rt.active_hash().to_string()),
                    state: rt.state_summary(),
                    fns: Some(m.fns.len()),
                    txs: Some(m.txs.len()),
                    invs: Some(m.invs.len()),
                    ios: Some(m.ios.len()),
                    packed_hex: Some(encode_hex(&packed)),
                    source: Some(format_module(m)),
                    swap_us: None,
                    states_explored: None,
                },
                Err(e) => ControlResp::err(format!("pack active module: {e}")),
            }
        }
        Err(e) => ControlResp::err(format!("invalid request json: {e}")),
    };

    if let Ok(json) = serde_json::to_string(&resp) {
        let mut w = &stream;
        let _ = writeln!(w, "{json}");
        let _ = w.flush();
    }
    swapped
}

/// Client helper: sends one `ControlReq` to a running live `ultra` executable over Unix socket.
#[cfg(unix)]
pub fn send_control_req(sock_path: &Path, req: &ControlReq) -> Result<ControlResp, String> {
    let mut stream = UnixStream::connect(sock_path)
        .map_err(|e| format!("connect `{}`: {e}", sock_path.display()))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let payload = serde_json::to_string(req).map_err(|e| format!("encode req: {e}"))?;
    writeln!(stream, "{payload}").map_err(|e| format!("write req: {e}"))?;
    stream.flush().map_err(|e| format!("flush req: {e}"))?;

    let mut reader = BufReader::new(stream);
    let mut resp_line = String::new();
    reader
        .read_line(&mut resp_line)
        .map_err(|e| format!("read resp: {e}"))?;
    serde_json::from_str::<ControlResp>(resp_line.trim())
        .map_err(|e| format!("decode resp: {e} (raw: `{}`)", resp_line.trim()))
}
