//! End-to-end verification for `examples/ultrahttp_actors` (v0.77 flagship zero-`cc`
//! concurrent stackless-fiber + typed-actor HTTP/1.1 server):
//!   1. Spock COI formal verification (`ext:0`, `167` reachable states, `exhaustive:true`).
//!   2. Zero-`cc` `ultrac_native_s3` (`env -i PATH=""`, `S2 == S3`, `nm -u` empty) build of
//!      `examples/ultrahttp_actors` + `ultrac check` parity + `ultrac test --native` (`59/59`).
//!   3. Deterministic `--dst 77077` replay (exact across repeated runs; distinct across seeds).
//!   4. Live concurrent HTTP/1.1 `GET /health` + `POST /echo` + `GET /stats` + graceful `/quit`
//!      round-trip against the zero-`cc` non-blocking server.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Barrier};
use std::time::Duration;

use ultra_check::{ModelCheckConfig, check_module, model_check};
use ultra_jit::aot::build_aot_executable;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    fn take(&mut self) -> Option<Child> {
        self.0.take()
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn read_http_response(reader: &mut BufReader<&mut TcpStream>) -> (u16, String, Vec<u8>) {
    let mut status_line = String::new();
    let n = reader
        .read_line(&mut status_line)
        .expect("read HTTP status line");
    assert!(n > 0, "unexpected EOF reading HTTP status line");
    let parts: Vec<&str> = status_line.trim_end().splitn(3, ' ').collect();
    assert_eq!(parts[0], "HTTP/1.1", "unexpected status line: {status_line:?}");
    let status: u16 = parts[1].parse().expect("valid HTTP status code");

    let mut content_length: usize = 0;
    let mut headers = String::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).expect("read HTTP header line");
        if line == "\r\n" || line == "\n" || line.is_empty() {
            break;
        }
        let lower = line.to_ascii_lowercase();
        if let Some(val) = lower.strip_prefix("content-length:") {
            content_length = val.trim().parse().expect("valid Content-Length");
        }
        headers.push_str(&line);
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body).expect("read HTTP body");
    }
    (status, headers, body)
}

#[test]
fn ultrahttp_actors_spock_formal_verification_e2e() {
    let app_dir = repo_root().join("examples/ultrahttp_actors");
    let (module, _) =
        ultra_ir::load_module_path(&app_dir).expect("parse examples/ultrahttp_actors");
    assert!(
        module.externs.is_empty(),
        "examples/ultrahttp_actors must be ext:0, found {} externs",
        module.externs.len()
    );
    let checked = check_module(module).expect("typecheck examples/ultrahttp_actors");
    let proof =
        model_check(&checked, ModelCheckConfig::default()).expect("model check ultrahttp_actors");
    assert_eq!(
        proof.states_explored, 167,
        "expected exact 167 COI states for examples/ultrahttp_actors"
    );
    assert!(
        proof.exhaustive,
        "examples/ultrahttp_actors formal model must be exhaustive:true"
    );
}

#[test]
fn ultrahttp_actors_zero_cc_dst_and_live_http_e2e() {
    let root = repo_root();
    let app_dir = root.join("examples/ultrahttp_actors");
    let ultrac_dir = root.join("examples/ultrac");
    let lib_dir = root.join("lib");
    let work_dir =
        std::env::temp_dir().join(format!("ultra_v077_http_actors_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work_dir);
    std::fs::create_dir_all(&work_dir).expect("create work dir");

    // 1. Bootstrap zero-`cc` `ultrac_native_s3` (S1 -> S2 -> S3 with `env -i PATH=""` and S2 == S3).
    let s1_exe = work_dir.join("ultrac_s1");
    let nat_s2 = work_dir.join("ultrac_nat_s2");
    let nat_s3 = work_dir.join("ultrac_nat_s3");
    let (uc_mod, _) = ultra_ir::load_module_path(&ultrac_dir).expect("parse examples/ultrac");
    let uc_checked = check_module(uc_mod).expect("check examples/ultrac");
    build_aot_executable(&uc_checked, &[], &s1_exe).expect("build ultrac_s1");

    let p_s2 = Command::new(&s1_exe)
        .args([
            "build",
            "--native",
            ultrac_dir.to_str().unwrap(),
            "-o",
            nat_s2.to_str().unwrap(),
            "--lib-dir",
            lib_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run ultrac_s1 build --native");
    assert!(
        p_s2.status.success(),
        "s1->s2 failed: {}",
        String::from_utf8_lossy(&p_s2.stderr)
    );

    let p_s3 = Command::new(&nat_s2)
        .env_clear()
        .env("PATH", "")
        .args([
            "build",
            "--native",
            ultrac_dir.to_str().unwrap(),
            "-o",
            nat_s3.to_str().unwrap(),
            "--lib-dir",
            lib_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run ultrac_nat_s2 build --native");
    assert!(
        p_s3.status.success(),
        "s2->s3 failed: {}",
        String::from_utf8_lossy(&p_s3.stderr)
    );
    assert_eq!(
        std::fs::read(&nat_s2).unwrap(),
        std::fs::read(&nat_s3).unwrap(),
        "ultrac S2 != S3 fixed-point mismatch"
    );

    // 2. Self-hosted `ultrac check` parity (`states:167 exhaustive:true`) with `env -i PATH=""`.
    let p_chk = Command::new(&nat_s3)
        .env_clear()
        .env("PATH", "")
        .args([
            "check",
            app_dir.to_str().unwrap(),
            "--lib-dir",
            lib_dir.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac check examples/ultrahttp_actors");
    assert!(
        p_chk.status.success(),
        "ultrac check failed: {}",
        String::from_utf8_lossy(&p_chk.stderr)
    );
    let chk_out = String::from_utf8_lossy(&p_chk.stdout);
    assert!(
        chk_out.contains("states:167") && chk_out.contains("exhaustive:true"),
        "unexpected ultrac check output: {chk_out:?}"
    );

    // 3. Zero-`cc` native inline tests (`61/61`) via `ultrac test --native`.
    let p_tst = Command::new(&nat_s3)
        .env_clear()
        .env("PATH", "")
        .args([
            "test",
            "--native",
            app_dir.to_str().unwrap(),
            "--lib-dir",
            lib_dir.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac test --native examples/ultrahttp_actors");
    assert!(
        p_tst.status.success(),
        "ultrac test --native failed: stdout={} stderr={}",
        String::from_utf8_lossy(&p_tst.stdout),
        String::from_utf8_lossy(&p_tst.stderr)
    );
    let tst_out = String::from_utf8_lossy(&p_tst.stdout);
    assert!(
        tst_out.contains("61/61 tests passed"),
        "expected 61/61 native tests passed, got:\n{tst_out}"
    );

    // 4. Build `examples/ultrahttp_actors` via zero-`cc` `ultrac_native_s3` (`env -i PATH=""`).
    let srv_bin = work_dir.join("ultrahttp_actors_native");
    let p_bld = Command::new(&nat_s3)
        .env_clear()
        .env("PATH", "")
        .args([
            "build",
            "--native",
            app_dir.to_str().unwrap(),
            "-o",
            srv_bin.to_str().unwrap(),
            "--lib-dir",
            lib_dir.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac build --native examples/ultrahttp_actors");
    assert!(
        p_bld.status.success(),
        "zero-cc build failed: stdout={} stderr={}",
        String::from_utf8_lossy(&p_bld.stdout),
        String::from_utf8_lossy(&p_bld.stderr)
    );

    // Verify `nm -u` is 100% empty (zero libc / zero dynamic imports) and valid codesign on macOS.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        let nm = Command::new("nm")
            .args(["-u", srv_bin.to_str().unwrap()])
            .output()
            .expect("nm -u");
        assert!(
            nm.status.success() && nm.stdout.is_empty(),
            "expected empty `nm -u` for zero-cc binary, got: {}",
            String::from_utf8_lossy(&nm.stdout)
        );
        let cs = Command::new("codesign")
            .args(["-v", srv_bin.to_str().unwrap()])
            .output()
            .expect("codesign -v");
        assert!(
            cs.status.success(),
            "codesign -v failed: {}",
            String::from_utf8_lossy(&cs.stderr)
        );
    }

    // 5. Deterministic `--dst 77077` replay (exact repeatability + distinct seeds).
    let p_dst_a = Command::new(&srv_bin)
        .args(["--dst", "77077"])
        .output()
        .expect("run --dst 77077 (run A)");
    assert!(
        p_dst_a.status.success(),
        "--dst 77077 failed: {}",
        String::from_utf8_lossy(&p_dst_a.stderr)
    );
    let p_dst_b = Command::new(&srv_bin)
        .args(["--dst", "77077"])
        .output()
        .expect("run --dst 77077 (run B)");
    assert!(p_dst_b.status.success());
    let dst_a = String::from_utf8_lossy(&p_dst_a.stdout);
    let dst_b = String::from_utf8_lossy(&p_dst_b.stdout);
    assert!(
        dst_a.contains("DST OK") && dst_a.contains("replay=EXACT"),
        "unexpected --dst 77077 output: {dst_a:?}"
    );
    assert_eq!(dst_a, dst_b, "repeated --dst 77077 output must be identical");

    let p_dst_c = Command::new(&srv_bin)
        .args(["--dst", "99991"])
        .output()
        .expect("run --dst 99991");
    assert!(p_dst_c.status.success());
    let dst_c = String::from_utf8_lossy(&p_dst_c.stdout);
    assert!(dst_c.contains("DST OK") && dst_c.contains("replay=EXACT"));
    assert_ne!(dst_a, dst_c, "distinct DST seeds should yield distinct digests");

    // 6. Live concurrent HTTP/1.1 `GET /health` + `POST /echo` + `GET /stats` + graceful `/quit`.
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        listener.local_addr().expect("local_addr").port()
    };

    let mut child = Command::new(&srv_bin)
        .args([port.to_string(), "64".to_string()])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn zero-cc ultrahttp_actors server");

    let mut stdout_reader = BufReader::new(child.stdout.take().expect("server stdout"));
    let mut ready_line = String::new();
    stdout_reader
        .read_line(&mut ready_line)
        .expect("read READY line from server");
    let mut guard = ChildGuard::new(child);
    assert!(
        ready_line.starts_with(&format!("READY port={port}")),
        "expected READY port={port}, got: {ready_line:?}"
    );

    const N_CLIENTS: usize = 8;
    let barrier = Arc::new(Barrier::new(N_CLIENTS));
    let mut handles = Vec::with_capacity(N_CLIENTS);

    for cid in 0..N_CLIENTS {
        let bar = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            let mut stream =
                TcpStream::connect(("127.0.0.1", port)).expect("connect to zero-cc server");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("set_read_timeout");
            stream
                .set_write_timeout(Some(Duration::from_secs(5)))
                .expect("set_write_timeout");

            bar.wait();

            // Keep-alive request 1: GET /health
            write!(
                stream,
                "GET /health HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"
            )
            .expect("write /health");
            stream.flush().expect("flush /health");
            {
                let mut reader = BufReader::new(&mut stream);
                let (code, hdrs, body) = read_http_response(&mut reader);
                assert_eq!(code, 200, "client {cid} /health status");
                assert_eq!(body, b"ok\n", "client {cid} /health body");
                assert!(
                    hdrs.to_ascii_lowercase().contains("connection: keep-alive"),
                    "expected keep-alive header, got: {hdrs:?}"
                );
            }

            // Keep-alive request 2: POST /echo on the SAME socket
            let payload = format!("fiber-actor-client-{cid}");
            write!(
                stream,
                "POST /echo HTTP/1.1\r\nHost: localhost:{port}\r\nContent-Length: {}\r\n\r\n{}",
                payload.len(),
                payload
            )
            .expect("write /echo");
            stream.flush().expect("flush /echo");
            {
                let mut reader = BufReader::new(&mut stream);
                let (code, _, body) = read_http_response(&mut reader);
                assert_eq!(code, 200, "client {cid} /echo status");
                assert_eq!(body, payload.as_bytes(), "client {cid} /echo payload");
            }
        }));
    }

    for h in handles {
        h.join().expect("concurrent client thread panicked");
    }

    // Verify `/stats` reflects all 16 concurrent requests.
    {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect /stats");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set_read_timeout");
        write!(
            stream,
            "GET /stats HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n"
        )
        .expect("write /stats");
        stream.flush().expect("flush /stats");
        let mut reader = BufReader::new(&mut stream);
        let (code, _, body) = read_http_response(&mut reader);
        assert_eq!(code, 200);
        let body_s = String::from_utf8_lossy(&body);
        assert!(
            body_s.contains("\"health_reqs\":8") && body_s.contains("\"echo_reqs\":8"),
            "unexpected /stats JSON: {body_s:?}"
        );
    }

    // Graceful `/quit` drain -> 200 OK `bye\n` + clean exit 0.
    {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect /quit");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set_read_timeout");
        write!(
            stream,
            "GET /quit HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"
        )
        .expect("write /quit");
        stream.flush().expect("flush /quit");
        let mut reader = BufReader::new(&mut stream);
        let (code, hdrs, body) = read_http_response(&mut reader);
        assert_eq!(code, 200);
        assert_eq!(body, b"bye\n");
        assert!(hdrs.to_ascii_lowercase().contains("connection: close"));
    }

    let mut srv = guard.take().expect("child process");
    let status = srv.wait().expect("wait for server exit");
    assert!(
        status.success(),
        "expected clean exit 0 after /quit, got {status:?}"
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}
