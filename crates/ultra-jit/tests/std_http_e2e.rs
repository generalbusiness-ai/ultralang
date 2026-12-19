use std::path::PathBuf;
use std::process::Command;
use ultra_jit::aot::build_aot_executable;

const HTTP_STD_SRC: &str = include_str!("../../../lib/web/http/lib.ultra");

fn unique_tmp(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "ultra_http_e2e_{label}_{}_{}",
        std::process::id(),
        stamp
    ))
}

fn build_http_aot_helper(work_dir: &std::path::Path) -> PathBuf {
    let helper_exe = work_dir.join("ultra_http_cli");

    let driver_src = r#"use web/http

io __e2e_read_u32_le (ptr, off)
  b0 = ptr_read_u8 ptr off
  b1 = ptr_read_u8 ptr (off + 1)
  b2 = ptr_read_u8 ptr (off + 2)
  b3 = ptr_read_u8 ptr (off + 3)
  return b0 | (b1 << 8) | (b2 << 16) | (b3 << 24)

io __e2e_push_hex (out:bytes, ptr, len)
  for i in 0..len
    c = ptr_read_u8 ptr i
    bytes_push_u8 out (const_get HTTP_HEX_UPPER ((c >> 4) & 15))
    bytes_push_u8 out (const_get HTTP_HEX_UPPER (c & 15))
  end
  return 0

io __e2e_run_batch (in_p, in_l, out_p, out_l)
  fb = file_read in_p in_l
  if fb == 0
    return 3
  end
  dp = bytes_ptr fb
  dl = bytes_len fb
  out = bytes_new 65536
  tmp = bytes_new 65536
  span = vec_new 2
  msg:HttpMsg = http_msg_new

  off = 0
  while off < dl
    op = ptr_read_u8 dp off
    off += 1
    if op == 'Q'
      # Request parse: u32 raw_len, raw, u32 key_len, key
      rl = __e2e_read_u32_le dp off
      off += 4
      rp = dp + off
      off += rl
      kl = __e2e_read_u32_le dp off
      off += 4
      kp = dp + off
      off += kl

      n = http_parse_req rp rl msg
      if n <= 0
        bytes_push out "RET " 4
        bytes_push_i64 out n
        bytes_push_u8 out 10
      else
        lk = 0
        lv_off = 0
        lv_len = 0
        if kl > 0
          lk = http_header_get msg rp kp kl span
          if lk != 0
            lv_off = vec_get span 0
            lv_len = vec_get span 1
          end
        end
        bytes_push out "OK " 3
        bytes_push_i64 out n
        bytes_push_u8 out ' '
        bytes_push_i64 out msg.version_minor
        bytes_push_u8 out ' '
        bytes_push_i64 out msg.content_length
        bytes_push_u8 out ' '
        bytes_push_i64 out msg.is_chunked
        bytes_push_u8 out ' '
        bytes_push_i64 out msg.keep_alive
        bytes_push_u8 out ' '
        bytes_push_i64 out (http_header_count msg)
        bytes_push_u8 out ' '
        __e2e_push_hex out (rp + msg.method_off) msg.method_len
        bytes_push_u8 out ' '
        __e2e_push_hex out (rp + msg.target_off) msg.target_len
        bytes_push_u8 out ' '
        __e2e_push_hex out (rp + msg.path_off) msg.path_len
        bytes_push_u8 out ' '
        __e2e_push_hex out (rp + msg.query_off) msg.query_len
        bytes_push_u8 out ' '
        __e2e_push_hex out (rp + msg.body_off) msg.body_len
        bytes_push_u8 out ' '
        bytes_push_i64 out lk
        bytes_push_u8 out ':'
        if lk != 0
          __e2e_push_hex out (rp + lv_off) lv_len
        end
        bytes_push_u8 out 10
      end
    elif op == 'S'
      # Response parse: u32 raw_len, raw, u32 key_len, key
      rl = __e2e_read_u32_le dp off
      off += 4
      rp = dp + off
      off += rl
      kl = __e2e_read_u32_le dp off
      off += 4
      kp = dp + off
      off += kl

      n = http_parse_resp rp rl msg
      if n <= 0
        bytes_push out "RET " 4
        bytes_push_i64 out n
        bytes_push_u8 out 10
      else
        lk = 0
        lv_off = 0
        lv_len = 0
        if kl > 0
          lk = http_header_get msg rp kp kl span
          if lk != 0
            lv_off = vec_get span 0
            lv_len = vec_get span 1
          end
        end
        bytes_push out "OK " 3
        bytes_push_i64 out n
        bytes_push_u8 out ' '
        bytes_push_i64 out msg.version_minor
        bytes_push_u8 out ' '
        bytes_push_i64 out msg.status_code
        bytes_push_u8 out ' '
        bytes_push_i64 out msg.content_length
        bytes_push_u8 out ' '
        bytes_push_i64 out msg.is_chunked
        bytes_push_u8 out ' '
        bytes_push_i64 out msg.keep_alive
        bytes_push_u8 out ' '
        bytes_push_i64 out (http_header_count msg)
        bytes_push_u8 out ' '
        __e2e_push_hex out (rp + msg.reason_off) msg.reason_len
        bytes_push_u8 out ' '
        __e2e_push_hex out (rp + msg.body_off) msg.body_len
        bytes_push_u8 out ' '
        bytes_push_i64 out lk
        bytes_push_u8 out ':'
        if lk != 0
          __e2e_push_hex out (rp + lv_off) lv_len
        end
        bytes_push_u8 out 10
      end
    elif op == 'P'
      # Exhaustive streaming prefix check: u8 mode ('Q'|'S'|'C'), u32 raw_len, raw
      mode = ptr_read_u8 dp off
      off += 1
      rl = __e2e_read_u32_le dp off
      off += 4
      rp = dp + off
      off += rl

      ok = 1
      fail_k = -1
      fail_rc = 0
      for k in 0..rl
        rc = 0
        if mode == 'Q'
          rc = http_parse_req rp k msg
        elif mode == 'S'
          rc = http_parse_resp rp k msg
        else
          rc = http_decode_chunked rp k tmp
        end
        if rc != 0
          ok = 0
          fail_k = k
          fail_rc = rc
          break
        end
      end
      final_rc = 0
      if mode == 'Q'
        final_rc = http_parse_req rp rl msg
      elif mode == 'S'
        final_rc = http_parse_resp rp rl msg
      else
        final_rc = http_decode_chunked rp rl tmp
      end
      bytes_push out "PFX " 4
      bytes_push_i64 out ok
      bytes_push_u8 out ' '
      bytes_push_i64 out fail_k
      bytes_push_u8 out ' '
      bytes_push_i64 out fail_rc
      bytes_push_u8 out ' '
      bytes_push_i64 out final_rc
      bytes_push_u8 out 10
    elif op == 'C'
      # Chunked decode: u32 raw_len, raw
      rl = __e2e_read_u32_le dp off
      off += 4
      rp = dp + off
      off += rl

      n = http_decode_chunked rp rl tmp
      if n <= 0
        bytes_push out "RET " 4
        bytes_push_i64 out n
        bytes_push_u8 out 10
      else
        bytes_push out "OK " 3
        bytes_push_i64 out n
        bytes_push_u8 out ' '
        bytes_push_i64 out (bytes_len tmp)
        bytes_push_u8 out ' '
        __e2e_push_hex out (bytes_ptr tmp) (bytes_len tmp)
        bytes_push_u8 out 10
      end
    elif op == 'E'
      # URL encode: u32 raw_len, raw
      rl = __e2e_read_u32_le dp off
      off += 4
      rp = dp + off
      off += rl
      el = url_encode rp rl tmp
      bytes_push out "OK " 3
      bytes_push_i64 out el
      bytes_push_u8 out ' '
      __e2e_push_hex out (bytes_ptr tmp) (bytes_len tmp)
      bytes_push_u8 out 10
    elif op == 'D'
      # URL decode: u8 plus_as_space, u32 raw_len, raw
      pas = ptr_read_u8 dp off
      off += 1
      rl = __e2e_read_u32_le dp off
      off += 4
      rp = dp + off
      off += rl
      ok = url_decode rp rl pas tmp
      bytes_push out "OK " 3
      bytes_push_i64 out ok
      bytes_push_u8 out ' '
      __e2e_push_hex out (bytes_ptr tmp) (bytes_len tmp)
      bytes_push_u8 out 10
    elif op == 'G'
      # URL query get: u32 q_len, q, u32 k_len, k
      ql = __e2e_read_u32_le dp off
      off += 4
      qp = dp + off
      off += ql
      kl = __e2e_read_u32_le dp off
      off += 4
      kp = dp + off
      off += kl
      ok = url_query_get qp ql kp kl tmp
      bytes_push out "OK " 3
      bytes_push_i64 out ok
      bytes_push_u8 out ' '
      __e2e_push_hex out (bytes_ptr tmp) (bytes_len tmp)
      bytes_push_u8 out 10
    elif op == 'W'
      # Writer / CRLF guard: u8 sub ('H'|'Q'|'S')
      sub = ptr_read_u8 dp off
      off += 1
      bytes_clear tmp
      if sub == 'H'
        nl = __e2e_read_u32_le dp off
        off += 4
        np = dp + off
        off += nl
        vl = __e2e_read_u32_le dp off
        off += 4
        vp = dp + off
        off += vl
        ok = http_write_header tmp np nl vp vl
        bytes_push out "OK " 3
        bytes_push_i64 out ok
        bytes_push_u8 out ' '
        __e2e_push_hex out (bytes_ptr tmp) (bytes_len tmp)
        bytes_push_u8 out 10
      elif sub == 'Q'
        ml = __e2e_read_u32_le dp off
        off += 4
        mp = dp + off
        off += ml
        tl = __e2e_read_u32_le dp off
        off += 4
        tp = dp + off
        off += tl
        hl = __e2e_read_u32_le dp off
        off += 4
        hp = dp + off
        off += hl
        el = __e2e_read_u32_le dp off
        off += 4
        ep = dp + off
        off += el
        bl = __e2e_read_u32_le dp off
        off += 4
        bp = dp + off
        off += bl
        ok = http_write_req tmp mp ml tp tl hp hl ep el bp bl
        bytes_push out "OK " 3
        bytes_push_i64 out ok
        bytes_push_u8 out ' '
        __e2e_push_hex out (bytes_ptr tmp) (bytes_len tmp)
        bytes_push_u8 out 10
      elif sub == 'S'
        sc = __e2e_read_u32_le dp off
        off += 4
        rl = __e2e_read_u32_le dp off
        off += 4
        rp = dp + off
        off += rl
        el = __e2e_read_u32_le dp off
        off += 4
        ep = dp + off
        off += el
        bl = __e2e_read_u32_le dp off
        off += 4
        bp = dp + off
        off += bl
        ok = http_write_resp tmp sc rp rl ep el bp bl
        bytes_push out "OK " 3
        bytes_push_i64 out ok
        bytes_push_u8 out ' '
        __e2e_push_hex out (bytes_ptr tmp) (bytes_len tmp)
        bytes_push_u8 out 10
      else
        return 6
      end
    else
      return 4
    end
  end

  if (file_write out_p out_l (bytes_ptr out) (bytes_len out)) != 0
    return 5
  end
  return 0

io main ()
  argc = arg_count
  if argc < 3
    exit 1
  end
  rc = __e2e_run_batch (arg_ptr 1) (arg_len 1) (arg_ptr 2) (arg_len 2)
  exit rc
"#;

    let driver_parsed = ultra_ir::parse_module(driver_src).expect("parse AOT http helper");
    assert!(
        driver_parsed.externs.is_empty(),
        "AOT http helper must remain ext:0"
    );
    let driver_checked = ultra_check::check_module(driver_parsed).expect("check AOT http helper");
    build_aot_executable(&driver_checked, &[], &helper_exe).expect("build AOT http helper");
    helper_exe
}

#[test]
fn std_http_differential_vs_python_and_anti_smuggling() {
    // 0. Verify standalone `std/http.ultra` is 100% pure UltraLang (`ext:0`),
    //    has >= 12 inline tests, and passes full static checking.
    let parsed = ultra_ir::parse_module_from_path(
        HTTP_STD_SRC,
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/web/http/lib.ultra"),
    )
    .expect("parse lib/web/http/lib.ultra");
    assert!(
        parsed.externs.is_empty(),
        "std/http.ultra must remain 100% pure UltraLang (ext:0)"
    );
    assert!(
        parsed.tests.len() >= 12,
        "std/http.ultra must contain >= 12 inline tests (found {})",
        parsed.tests.len()
    );
    let inline_test_count = parsed.tests.len();
    ultra_check::check_module(parsed).expect("check std/http.ultra");

    // 1. Build AOT helper wrapping `std/http.ultra` (zero edits to parser.rs!).
    let work_dir = unique_tmp("diff");
    std::fs::create_dir_all(&work_dir).expect("create work dir");
    let helper_exe = build_http_aot_helper(&work_dir);

    // 2. Run 115+ differential & security test cases vs Python `http.client` & `urllib.parse`.
    let py_script = r#"
import http.client
import io
import os
import struct
import subprocess
import sys
import urllib.parse

helper = sys.argv[1]
work = sys.argv[2]

batch_in = os.path.join(work, "batch.bin")
batch_out = os.path.join(work, "batch.out")


class FakeSocket:
    def __init__(self, data: bytes):
        self._buf = io.BytesIO(data)

    def makefile(self, mode):
        return self._buf


def py_parse_resp(raw: bytes, method: str = "GET"):
    resp = http.client.HTTPResponse(FakeSocket(raw), method=method)
    resp.begin()
    body = resp.read()
    return resp, body


def pack_u32_bytes(b: bytes) -> bytes:
    return struct.pack("<I", len(b)) + b


ops = []
meta = []


def add_req(label, raw: bytes, lookup: bytes, expected):
    ops.append(b"Q" + pack_u32_bytes(raw) + pack_u32_bytes(lookup))
    meta.append(("Q", label, raw, lookup, expected))


def add_resp(label, raw: bytes, lookup: bytes, expected_mode="py", expected_extra=None):
    ops.append(b"S" + pack_u32_bytes(raw) + pack_u32_bytes(lookup))
    meta.append(("S", label, raw, lookup, (expected_mode, expected_extra)))


def add_prefix(label, mode: bytes, raw: bytes, expected_final: int):
    ops.append(b"P" + mode + pack_u32_bytes(raw))
    meta.append(("P", label, mode, raw, expected_final))


def add_chunked(label, raw: bytes, expected_kind: str, expected_payload=None, expected_consumed=None):
    ops.append(b"C" + pack_u32_bytes(raw))
    meta.append(("C", label, raw, expected_kind, (expected_payload, expected_consumed)))


def add_url_enc(label, raw: bytes):
    ops.append(b"E" + pack_u32_bytes(raw))
    meta.append(("E", label, raw, None, None))


def add_url_dec(label, plus_as_space: int, raw: bytes, expect_ok: bool):
    ops.append(b"D" + bytes([plus_as_space]) + pack_u32_bytes(raw))
    meta.append(("D", label, plus_as_space, raw, expect_ok))


def add_query(label, q: bytes, key: bytes, expect_ok: bool, expected_val=None):
    ops.append(b"G" + pack_u32_bytes(q) + pack_u32_bytes(key))
    meta.append(("G", label, q, key, (expect_ok, expected_val)))


def add_write_hdr(label, name: bytes, val: bytes, expect_ok: bool):
    ops.append(b"WH" + pack_u32_bytes(name) + pack_u32_bytes(val))
    meta.append(("WH", label, name, val, expect_ok))


def add_write_req(label, method: bytes, target: bytes, host: bytes, hdrs: bytes, body: bytes, expect_ok: bool):
    ops.append(
        b"WQ"
        + pack_u32_bytes(method)
        + pack_u32_bytes(target)
        + pack_u32_bytes(host)
        + pack_u32_bytes(hdrs)
        + pack_u32_bytes(body)
    )
    meta.append(("WQ", label, (method, target, host, hdrs, body), None, expect_ok))


def add_write_resp(label, status: int, reason: bytes, hdrs: bytes, body: bytes, expect_ok: bool):
    ops.append(
        b"WS"
        + struct.pack("<I", status)
        + pack_u32_bytes(reason)
        + pack_u32_bytes(hdrs)
        + pack_u32_bytes(body)
    )
    meta.append(("WS", label, (status, reason, hdrs, body), None, expect_ok))


# =============================================================================
# A. Valid HTTP/1.1 & HTTP/1.0 Requests (16 cases)
# =============================================================================
add_req(
    "req_get_basic",
    b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n",
    b"host",
    dict(n=37, ver=1, cl=-1, ch=0, ka=1, hc=1, m=b"GET", t=b"/", p=b"/", q=b"", b=b"", lk=(1, b"example.com")),
)
add_req(
    "req_get_query_and_ows",
    b"GET /search?q=rust+lang&page=3 HTTP/1.1\r\nHost: search.local:8080\r\nAccept: \t text/html \t\r\nX-Trace: 99\r\n\r\n",
    b"ACCEPT",
    dict(n=104, ver=1, cl=-1, ch=0, ka=1, hc=3, m=b"GET", t=b"/search?q=rust+lang&page=3", p=b"/search", q=b"q=rust+lang&page=3", b=b"", lk=(1, b"text/html")),
)
add_req(
    "req_get_empty_query",
    b"GET /items? HTTP/1.1\r\nHost: a.b\r\n\r\n",
    b"x-none",
    dict(n=35, ver=1, cl=-1, ch=0, ka=1, hc=1, m=b"GET", t=b"/items?", p=b"/items", q=b"", b=b"", lk=(0, b"")),
)
add_req(
    "req_post_json_and_pipelined",
    b'POST /api HTTP/1.1\r\nHost: api.io\r\nContent-Type: application/json\r\nContent-Length: 10\r\n\r\n{"ok":123}GET /next',
    b"content-type",
    dict(n=98, ver=1, cl=10, ch=0, ka=1, hc=3, m=b"POST", t=b"/api", p=b"/api", q=b"", b=b'{"ok":123}', lk=(1, b"application/json")),
)
bin_body = b"\x00\x01\r\n\xffhello\x00"
add_req(
    "req_put_binary_body",
    b"PUT /blob HTTP/1.1\r\nHost: s.io\r\nContent-Length: " + str(len(bin_body)).encode() + b"\r\n\r\n" + bin_body,
    b"HOST",
    dict(n=54 + len(bin_body), ver=1, cl=len(bin_body), ch=0, ka=1, hc=2, m=b"PUT", t=b"/blob", p=b"/blob", q=b"", b=bin_body, lk=(1, b"s.io")),
)
add_req(
    "req_options_star",
    b"OPTIONS * HTTP/1.1\r\nHost: example.org\r\n\r\n",
    b"host",
    dict(n=41, ver=1, cl=-1, ch=0, ka=1, hc=1, m=b"OPTIONS", t=b"*", p=b"*", q=b"", b=b"", lk=(1, b"example.org")),
)
add_req(
    "req_connect_authority",
    b"CONNECT proxy.example:443 HTTP/1.1\r\nHost: proxy.example:443\r\n\r\n",
    b"host",
    dict(n=63, ver=1, cl=-1, ch=0, ka=1, hc=1, m=b"CONNECT", t=b"proxy.example:443", p=b"proxy.example:443", q=b"", b=b"", lk=(1, b"proxy.example:443")),
)
add_req(
    "req_custom_tchar_method",
    b"M-SEARCH /ssdp HTTP/1.1\r\nHost: 239.255.255.250:1900\r\n\r\n",
    b"host",
    dict(n=55, ver=1, cl=-1, ch=0, ka=1, hc=1, m=b"M-SEARCH", t=b"/ssdp", p=b"/ssdp", q=b"", b=b"", lk=(1, b"239.255.255.250:1900")),
)
add_req(
    "req_v11_conn_close",
    b"DELETE /r/1 HTTP/1.1\r\nHost: h\r\nConnection: keep-alive, close\r\n\r\n",
    b"connection",
    dict(n=64, ver=1, cl=-1, ch=0, ka=0, hc=2, m=b"DELETE", t=b"/r/1", p=b"/r/1", q=b"", b=b"", lk=(1, b"keep-alive, close")),
)
add_req(
    "req_v10_no_host_default_close",
    b"GET /legacy HTTP/1.0\r\nUser-Agent: old\r\n\r\n",
    b"user-agent",
    dict(n=41, ver=0, cl=-1, ch=0, ka=0, hc=1, m=b"GET", t=b"/legacy", p=b"/legacy", q=b"", b=b"", lk=(1, b"old")),
)
add_req(
    "req_v10_keep_alive",
    b"HEAD /ping HTTP/1.0\r\nConnection: Keep-Alive\r\n\r\n",
    b"connection",
    dict(n=47, ver=0, cl=-1, ch=0, ka=1, hc=1, m=b"HEAD", t=b"/ping", p=b"/ping", q=b"", b=b"", lk=(1, b"Keep-Alive")),
)
add_req(
    "req_cl_zero",
    b"POST /empty HTTP/1.1\r\nHost: a\r\nContent-Length: 0\r\n\r\n",
    b"content-length",
    dict(n=52, ver=1, cl=0, ch=0, ka=1, hc=2, m=b"POST", t=b"/empty", p=b"/empty", q=b"", b=b"", lk=(1, b"0")),
)
add_req(
    "req_cl_identical_dup_and_comma",
    b"POST /dup HTTP/1.1\r\nHost: a\r\nContent-Length: 5, 5\r\nContent-Length: 05\r\n\r\nhello",
    b"host",
    dict(n=78, ver=1, cl=5, ch=0, ka=1, hc=3, m=b"POST", t=b"/dup", p=b"/dup", q=b"", b=b"hello", lk=(1, b"a")),
)
add_req(
    "req_chunked_simple",
    b"POST /stream HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: CHUNKED\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
    b"transfer-encoding",
    dict(n=62, ver=1, cl=-1, ch=1, ka=1, hc=2, m=b"POST", t=b"/stream", p=b"/stream", q=b"", b=b"", lk=(1, b"CHUNKED")),
)
add_req(
    "req_chunked_gzip_multi_header",
    b"POST /gz HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: gzip\r\nTransfer-Encoding: chunked\r\n\r\n",
    b"host",
    dict(n=83, ver=1, cl=-1, ch=1, ka=1, hc=3, m=b"POST", t=b"/gz", p=b"/gz", q=b"", b=b"", lk=(1, b"a")),
)
add_req(
    "req_ipv6_host_and_empty_header_val",
    b"GET /v6 HTTP/1.1\r\nHost: [::1]:9000\r\nX-Empty:\r\n\r\n",
    b"x-empty",
    dict(n=48, ver=1, cl=-1, ch=0, ka=1, hc=2, m=b"GET", t=b"/v6", p=b"/v6", q=b"", b=b"", lk=(1, b"")),
)

# =============================================================================
# B. Valid HTTP/1.1 & HTTP/1.0 Responses — Differential vs Python `http.client` (16 cases)
# =============================================================================
resp_cases = [
    ("resp_200_text", b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 11\r\n\r\nhello world", b"content-type"),
    ("resp_201_created", b"HTTP/1.1 201 Created\r\nLocation: /items/7\r\nContent-Length: 2\r\n\r\n{}", b"location"),
    ("resp_204_no_content", b"HTTP/1.1 204 No Content\r\nX-Req: 1\r\n\r\n", b"x-req"),
    ("resp_301_redirect", b"HTTP/1.1 301 Moved Permanently\r\nLocation: https://example.com/\r\nContent-Length: 0\r\n\r\n", b"LOCATION"),
    ("resp_304_not_modified", b"HTTP/1.1 304 Not Modified\r\nETag: \"v1\"\r\nContent-Length: 999\r\n\r\n", b"etag"),
    ("resp_404_not_found", b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found", b"connection"),
    ("resp_500_error", b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\n\r\noops", b"content-length"),
    ("resp_200_empty_reason_sp", b"HTTP/1.1 200 \r\nContent-Length: 3\r\n\r\nabc", b"content-length"),
    ("resp_200_no_reason", b"HTTP/1.1 200\r\nContent-Length: 3\r\n\r\nxyz", b"content-length"),
    ("resp_200_binary_body", b"HTTP/1.1 200 OK\r\nContent-Length: " + str(len(bin_body)).encode() + b"\r\n\r\n" + bin_body, b"content-length"),
    ("resp_v10_200_cl", b"HTTP/1.0 200 OK\r\nServer: py\r\nContent-Length: 4\r\n\r\ntest", b"server"),
    ("resp_v10_keepalive", b"HTTP/1.0 200 OK\r\nConnection: keep-alive\r\nContent-Length: 2\r\n\r\nok", b"connection"),
    ("resp_v10_eof_streaming", b"HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\n\r\nstreamed-to-eof", b"content-type"),
    ("resp_v11_chunked_hdr", b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nX-Stream: yes\r\n\r\n5\r\nhello\r\n0\r\n\r\n", b"x-stream"),
    ("resp_200_ows_and_colon_in_val", b"HTTP/1.1 200 OK\r\nX-Time:  \t12:34:56 \t\r\nContent-Length: 0\r\n\r\n", b"x-time"),
    ("resp_418_teapot", b"HTTP/1.1 418 I'm a teapot\r\nContent-Length: 3\r\n\r\ntea", b"x-missing"),
]
for label, raw, lk in resp_cases:
    add_resp(label, raw, lk, expected_mode="py")

# =============================================================================
# C. Exhaustive Byte-by-Byte Streaming Prefix Tests (8 messages)
# =============================================================================
prefix_cases = [
    ("pfx_req_get", b"Q", b"GET /a?b=1 HTTP/1.1\r\nHost: ex.com\r\n\r\n"),
    ("pfx_req_post_body", b"Q", b"POST /x HTTP/1.1\r\nHost: ex.com\r\nContent-Length: 6\r\n\r\n123456"),
    ("pfx_req_chunked_hdr", b"Q", b"POST /c HTTP/1.1\r\nHost: ex.com\r\nTransfer-Encoding: chunked\r\n\r\n"),
    ("pfx_resp_200", b"S", b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello"),
    ("pfx_resp_404", b"S", b"HTTP/1.0 404 Not Found\r\nContent-Length: 3\r\n\r\n404"),
    ("pfx_chunked_multi", b"C", b"4;a=1\r\nWiki\r\n5\r\npedia\r\n0\r\nX-T: ok\r\n\r\n"),
    ("pfx_chunked_empty", b"C", b"0\r\n\r\n"),
    ("pfx_chunked_binary", b"C", b"5\r\n\x00\r\n\xff!\r\n0\r\n\r\n"),
]
for label, mode, raw in prefix_cases:
    add_prefix(label, mode, raw, len(raw))

# =============================================================================
# D. Chunked Transfer-Encoding Differential vs Python `http.client` (14 cases + 64KB!)
# =============================================================================
def encode_chunks(parts, ext_fn=None, trailers=b""):
    out = bytearray()
    for idx, p in enumerate(parts):
        ext = ext_fn(idx) if ext_fn else b""
        sz_hex = format(len(p), "X" if idx % 2 == 0 else "x").encode()
        out += sz_hex + ext + b"\r\n" + p + b"\r\n"
    out += b"0\r\n" + trailers + b"\r\n"
    return bytes(out)

# Build deterministic 64 KiB payload split across 47 varying chunk sizes
big_64k = bytes((i * 73 + (i >> 3) * 19 + 7) & 0xFF for i in range(65536))
big_parts = []
pos = 0
step = 17
while pos < len(big_64k):
    take = min(step, len(big_64k) - pos)
    big_parts.append(big_64k[pos:pos + take])
    pos += take
    step = ((step * 3) % 4093) + 13
big_64k_wire = encode_chunks(big_parts, trailers=b"X-Total: 65536\r\n")

valid_chunked = [
    ("ch_empty", b"0\r\n\r\n"),
    ("ch_leading_zeros", b"0000\r\n\r\n"),
    ("ch_single", b"5\r\nhello\r\n0\r\n\r\n"),
    ("ch_multi_mixed_hex", b"a\r\n0123456789\r\nF\r\nabcdefghijklmno\r\n0\r\n\r\n"),
    ("ch_extensions", b'5;ext=1;flag;q="a \\"b\\" c"\r\nHello\r\n6 ; k = v\r\n World\r\n0;fin=true\r\n\r\n'),
    ("ch_trailers", b"4\r\npart\r\n0\r\nX-Hash: abc123\r\nX-Sig: deadbeef\r\n\r\n"),
    ("ch_binary_embedded_crlf_and_zero", encode_chunks([b"\x00\r\n0\r\n\r\n\xff", b"\x01\x02\x03"])),
    ("ch_64kb_payload", big_64k_wire),
]
for label, wire in valid_chunked:
    # Differential oracle: wrap in HTTP/1.1 200 chunked response and decode via Python http.client!
    _, py_decoded = py_parse_resp(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n" + wire)
    add_chunked(label, wire, "valid", expected_payload=py_decoded, expected_consumed=len(wire))

# Pipelined extra bytes after chunked terminator
add_chunked("ch_pipelined_extra", b"3\r\nabc\r\n0\r\n\r\nNEXT_MSG", "valid", expected_payload=b"abc", expected_consumed=13)

# Malformed chunked inputs (must return -1)
bad_chunked = [
    ("ch_bad_negative", b"-5\r\nhello\r\n0\r\n\r\n"),
    ("ch_bad_non_hex", b"1G\r\nhello\r\n0\r\n\r\n"),
    ("ch_bad_0x_prefix", b"0x5\r\nhello\r\n0\r\n\r\n"),
    ("ch_bad_overflow_hex", b"FFFFFFFFFFFFFFFF0\r\na\r\n0\r\n\r\n"),
    ("ch_bad_trailing_sp", b"5 \r\nhello\r\n0\r\n\r\n"),
    ("ch_bad_leading_sp", b" 5\r\nhello\r\n0\r\n\r\n"),
    ("ch_bad_missing_data_crlf", b"5\r\nhelloXX0\r\n\r\n"),
    ("ch_bad_bare_lf", b"5\nhello\n0\n\n"),
    ("ch_bad_trailer_obs_fold", b"0\r\n folded: 1\r\n\r\n"),
    ("ch_bad_ext_empty_name", b"0;=1\r\n\r\n"),
]
for label, wire in bad_chunked:
    add_chunked(label, wire, "err")

# =============================================================================
# E. RFC 3986 URL Percent-Encode/Decode & Query Differential vs `urllib.parse` (34 cases)
# =============================================================================
url_enc_cases = [
    ("url_enc_empty", b""),
    ("url_enc_unreserved", b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.~"),
    ("url_enc_spaces_and_punct", b"hello world/a?b=c&d=100%!@#^*()+[]{}|\\:;\"'<>,`"),
    ("url_enc_utf8_emoji_cjk", "café 日本語 🚀".encode("utf-8")),
    ("url_enc_all_256_bytes", bytes(range(256))),
    ("url_enc_percent_literal", b"%20%25%00"),
    ("url_enc_crlf_nul", b"a\r\nb\x00c\td"),
]
for label, raw in url_enc_cases:
    add_url_enc(label, raw)

url_dec_valid = [
    ("url_dec_empty", 0, b""),
    ("url_dec_plain", 0, b"hello-world_1.2~"),
    ("url_dec_upper_lower_hex", 0, b"%41%61%2f%2F%00%ff%FF"),
    ("url_dec_plus_literal", 0, b"a+b%2Bc+d"),
    ("url_dec_plus_as_space", 1, b"a+b%2Bc+d%20e"),
    ("url_dec_utf8", 0, urllib.parse.quote("café 日本語 🚀", safe="").encode("ascii")),
    ("url_dec_all_256", 0, urllib.parse.quote(bytes(range(256)), safe=b"").encode("ascii")),
]
for label, pas, raw in url_dec_valid:
    add_url_dec(label, pas, raw, True)

url_dec_invalid = [
    ("url_dec_bad_trailing_pct", 0, b"abc%"),
    ("url_dec_bad_one_hex", 0, b"abc%2"),
    ("url_dec_bad_non_hex_zz", 0, b"abc%ZZ"),
    ("url_dec_bad_non_hex_g0", 0, b"%G0"),
    ("url_dec_bad_non_hex_0g", 1, b"x=%0g"),
    ("url_dec_bad_pct_space", 1, b"% 2"),
]
for label, pas, raw in url_dec_invalid:
    add_url_dec(label, pas, raw, False)

query_cases = [
    ("q_simple_first", b"a=1&b=2&c=3", b"a"),
    ("q_simple_last", b"a=1&b=2&c=3", b"c"),
    ("q_plus_and_pct", b"a=1&msg=hello+world%21%20%2B&z=9", b"msg"),
    ("q_encoded_key", b"user%20name=alice+smith&role=admin", b"user name"),
    ("q_empty_val", b"a=&b=2", b"a"),
    ("q_flag_no_eq", b"debug&v=1", b"debug"),
    ("q_eq_in_val", b"tok=abc==&next=1", b"tok"),
    ("q_empty_segments", b"&&k=v&&", b"k"),
    ("q_duplicate_takes_first", b"x=first&x=second", b"x"),
    ("q_utf8_val", b"city=S%C3%A3o+Paulo", b"city"),
    ("q_missing", b"a=1&b=2", b"missing"),
    ("q_empty_query", b"", b"a"),
]
for label, q, key in query_cases:
    parsed_qs = urllib.parse.parse_qs(q.decode("ascii"), keep_blank_values=True)
    k_str = key.decode("utf-8")
    if k_str in parsed_qs:
        add_query(label, q, key, True, parsed_qs[k_str][0].encode("utf-8"))
    else:
        add_query(label, q, key, False, b"")

# Malformed percent in query value must return 0
add_query("q_malformed_val", b"ok=1&bad=%ZZ", b"bad", False, b"")

# =============================================================================
# F. 23 RFC 9112 Anti-Smuggling & CRLF Injection Attack Vectors (ALL rejected!)
# =============================================================================
smuggle_req_vectors = [
    ("atk_01_cl_te", b"POST / HTTP/1.1\r\nHost: v\r\nContent-Length: 4\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"),
    ("atk_02_te_cl", b"POST / HTTP/1.1\r\nHost: v\r\nTransfer-Encoding: chunked\r\nContent-Length: 4\r\n\r\n0\r\n\r\n"),
    ("atk_03_dup_conflict_cl", b"POST / HTTP/1.1\r\nHost: v\r\nContent-Length: 4\r\nContent-Length: 8\r\n\r\n12345678"),
    ("atk_04_comma_conflict_cl", b"POST / HTTP/1.1\r\nHost: v\r\nContent-Length: 4, 6\r\n\r\n123456"),
    ("atk_05_neg_cl", b"POST / HTTP/1.1\r\nHost: v\r\nContent-Length: -1\r\n\r\n"),
    ("atk_06_plus_cl", b"POST / HTTP/1.1\r\nHost: v\r\nContent-Length: +5\r\n\r\n12345"),
    ("atk_07_alpha_cl", b"POST / HTTP/1.1\r\nHost: v\r\nContent-Length: 5abc\r\n\r\n12345"),
    ("atk_08_overflow_cl", b"POST / HTTP/1.1\r\nHost: v\r\nContent-Length: 99999999999999999999\r\n\r\n"),
    ("atk_09_missing_host_v11", b"GET / HTTP/1.1\r\nUser-Agent: x\r\n\r\n"),
    ("atk_10_dup_host", b"GET / HTTP/1.1\r\nHost: a.com\r\nHost: b.com\r\n\r\n"),
    ("atk_11_host_userinfo_smuggle", b"GET / HTTP/1.1\r\nHost: good@evil.com\r\n\r\n"),
    ("atk_12_host_space_smuggle", b"GET / HTTP/1.1\r\nHost: a.com b.com\r\n\r\n"),
    ("atk_13_dup_chunked_te", b"POST / HTTP/1.1\r\nHost: v\r\nTransfer-Encoding: chunked, chunked\r\n\r\n"),
    ("atk_14_non_final_chunked_te", b"POST / HTTP/1.1\r\nHost: v\r\nTransfer-Encoding: chunked, gzip\r\n\r\n"),
    ("atk_15_obfuscated_te_xchunked", b"POST / HTTP/1.1\r\nHost: v\r\nTransfer-Encoding: xchunked\r\n\r\n"),
    ("atk_16_obfuscated_te_vtab", b"POST / HTTP/1.1\r\nHost: v\r\nTransfer-Encoding: \x0bchunked\r\n\r\n"),
    ("atk_17_space_before_colon", b"POST / HTTP/1.1\r\nHost: v\r\nTransfer-Encoding : chunked\r\n\r\n"),
    ("atk_18_obs_fold_sp", b"GET / HTTP/1.1\r\nHost: v\r\nX-A: 1\r\n continued\r\n\r\n"),
    ("atk_19_obs_fold_tab", b"GET / HTTP/1.1\r\nHost: v\r\nX-A: 1\r\n\tcontinued\r\n\r\n"),
    ("atk_20_bare_lf", b"GET / HTTP/1.1\nHost: v\n\n"),
    ("atk_21_bare_cr_split", b"GET / HTTP/1.1\r\nHost: v\rX-Evil: 1\r\n\r\n"),
    ("atk_22_nul_in_header", b"GET / HTTP/1.1\r\nHost: v\r\nX-A: a\x00b\r\n\r\n"),
    ("atk_23_leading_crlf_desync", b"\r\nGET / HTTP/1.1\r\nHost: v\r\n\r\n"),
    ("atk_24_bad_http_version", b"GET / HTTP/2.0\r\nHost: v\r\n\r\n"),
]
for label, raw in smuggle_req_vectors:
    add_req(label, raw, b"", expected="ERR")

smuggle_resp_vectors = [
    ("atk_resp_te_cl", b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 5\r\n\r\n0\r\n\r\n"),
    ("atk_resp_status_099", b"HTTP/1.1 099 Bad\r\n\r\n"),
    ("atk_resp_status_4digit", b"HTTP/1.1 2000 Bad\r\n\r\n"),
    ("atk_resp_bare_lf", b"HTTP/1.1 200 OK\nContent-Length: 0\n\n"),
]
for label, raw in smuggle_resp_vectors:
    add_resp(label, raw, b"", expected_mode="err")

# Serializer CRLF-injection guards + valid serialization checks
add_write_hdr("ser_hdr_ok", b"X-Test", b"hello-123", True)
add_write_hdr("ser_hdr_crlf_name", b"X-Bad\r\nEvil", b"1", False)
add_write_hdr("ser_hdr_colon_name", b"X-Bad:Name", b"1", False)
add_write_hdr("ser_hdr_crlf_val", b"X-Ok", b"val\r\nSet-Cookie: pwn=1", False)
add_write_hdr("ser_hdr_lf_val", b"X-Ok", b"val\nSet-Cookie: pwn=1", False)
add_write_req("ser_req_ok", b"POST", b"/items?a=1", b"api.example.com", b"Accept: */*\r\n", b"payload", True)
add_write_req("ser_req_crlf_target", b"GET", b"/ok\r\nEvil: 1", b"a.com", b"", b"", False)
add_write_req("ser_req_crlf_host", b"GET", b"/ok", b"a.com\r\nX: 1", b"", b"", False)
add_write_req("ser_req_smuggle_cl_in_extra", b"POST", b"/ok", b"a.com", b"Content-Length: 99\r\n", b"abc", False)
add_write_resp("ser_resp_ok", 200, b"OK", b"Content-Type: text/plain\r\n", b"hello", True)
add_write_resp("ser_resp_crlf_reason", 200, b"OK\r\nSet-Cookie: x=1", b"", b"", False)
add_write_resp("ser_resp_204_with_body", 204, b"No Content", b"", b"bad", False)

with open(batch_in, "wb") as f:
    for item in ops:
        f.write(item)

res = subprocess.run([helper, "batch", batch_in, batch_out], capture_output=True, text=True)
if res.returncode != 0:
    print(f"HELPER FAILED rc={res.returncode} stdout={res.stdout} stderr={res.stderr}", file=sys.stderr)
    sys.exit(1)

with open(batch_out, "r", encoding="ascii") as f:
    lines = [line.rstrip("\n") for line in f]

assert len(lines) == len(meta), f"output line count mismatch: {len(lines)} != {len(meta)}"

passed = 0
attack_rejected = 0
failures = []

for idx, (line, m) in enumerate(zip(lines, meta)):
    op, label, a, b, exp = m
    if op == "Q":
        if exp == "ERR":
            if line == "RET -1":
                passed += 1
                attack_rejected += 1
            else:
                failures.append(f"{label}: expected RET -1, got {line!r}")
        else:
            parts = line.split(" ")
            if len(parts) != 13 or parts[0] != "OK":
                failures.append(f"{label}: unexpected line {line!r}")
                continue
            got = dict(
                n=int(parts[1]),
                ver=int(parts[2]),
                cl=int(parts[3]),
                ch=int(parts[4]),
                ka=int(parts[5]),
                hc=int(parts[6]),
                m=bytes.fromhex(parts[7]),
                t=bytes.fromhex(parts[8]),
                p=bytes.fromhex(parts[9]),
                q=bytes.fromhex(parts[10]),
                b=bytes.fromhex(parts[11]),
            )
            lk_f, lk_hex = parts[12].split(":", 1)
            got["lk"] = (int(lk_f), bytes.fromhex(lk_hex))
            if got == exp:
                passed += 1
            else:
                failures.append(f"{label}: mismatch got={got!r} exp={exp!r}")
    elif op == "S":
        mode, _ = exp
        if mode == "err":
            if line == "RET -1":
                passed += 1
                attack_rejected += 1
            else:
                failures.append(f"{label}: expected RET -1, got {line!r}")
        else:
            parts = line.split(" ")
            if len(parts) != 11 or parts[0] != "OK":
                failures.append(f"{label}: unexpected line {line!r}")
                continue
            got_n = int(parts[1])
            got_ver = int(parts[2])
            got_st = int(parts[3])
            got_cl = int(parts[4])
            got_ch = int(parts[5])
            got_ka = int(parts[6])
            got_reason = bytes.fromhex(parts[8])
            got_body = bytes.fromhex(parts[9])
            lk_f, lk_hex = parts[10].split(":", 1)
            got_lk = (int(lk_f), bytes.fromhex(lk_hex))

            py_resp, py_body = py_parse_resp(a)
            py_ver = 1 if py_resp.version == 11 else 0
            py_reason = py_resp.reason.encode("latin-1")
            py_hdr_val = py_resp.getheader(b.decode("ascii")) if b else None
            exp_lk = (1, py_hdr_val.strip().encode("latin-1")) if py_hdr_val is not None else (0, b"")

            ok_case = True
            if got_ver != py_ver or got_st != py_resp.status or got_reason != py_reason:
                ok_case = False
            if got_lk != exp_lk:
                ok_case = False
            # For fixed-length or no-body responses, compare body directly vs Python http.client;
            # for chunked or EOF-streaming responses, header_len was returned and body is streamed separately.
            if got_ch == 1:
                if not py_resp.chunked:
                    ok_case = False
            elif got_cl >= 0:
                if got_body != py_body:
                    ok_case = False
            else:
                if got_st in (204, 304) and got_body != b"":
                    ok_case = False
            if ok_case:
                passed += 1
            else:
                failures.append(
                    f"{label}: resp mismatch got=(ver={got_ver},st={got_st},r={got_reason!r},b={got_body!r},lk={got_lk!r}) "
                    f"py=(ver={py_ver},st={py_resp.status},r={py_reason!r},b={py_body!r},lk={exp_lk!r})"
                )
    elif op == "P":
        parts = line.split(" ")
        if parts == ["PFX", "1", "-1", "0", str(exp)]:
            passed += 1
        else:
            failures.append(f"{label}: streaming prefix failure {line!r} (expected final {exp})")
    elif op == "C":
        kind = b
        exp_payload, exp_consumed = exp
        if kind == "err":
            if line == "RET -1":
                passed += 1
                attack_rejected += 1
            else:
                failures.append(f"{label}: expected RET -1, got {line!r}")
        else:
            parts = line.split(" ")
            if len(parts) != 4 or parts[0] != "OK":
                failures.append(f"{label}: unexpected chunked line {line!r}")
                continue
            got_n = int(parts[1])
            got_dlen = int(parts[2])
            got_data = bytes.fromhex(parts[3])
            if got_n == exp_consumed and got_dlen == len(exp_payload) and got_data == exp_payload:
                passed += 1
            else:
                failures.append(
                    f"{label}: chunked mismatch n={got_n}/{exp_consumed} dlen={got_dlen}/{len(exp_payload)} eq={got_data == exp_payload}"
                )
    elif op == "E":
        parts = line.split(" ")
        if len(parts) != 3 or parts[0] != "OK":
            failures.append(f"{label}: unexpected url_encode line {line!r}")
            continue
        got_len = int(parts[1])
        got_enc = bytes.fromhex(parts[2])
        exp_enc = urllib.parse.quote(a, safe=b"").encode("ascii")
        if got_len == len(exp_enc) and got_enc == exp_enc:
            passed += 1
        else:
            failures.append(f"{label}: url_encode mismatch got={got_enc!r} exp={exp_enc!r}")
    elif op == "D":
        parts = line.split(" ")
        if len(parts) != 3 or parts[0] != "OK":
            failures.append(f"{label}: unexpected url_decode line {line!r}")
            continue
        got_ok = int(parts[1])
        got_dec = bytes.fromhex(parts[2])
        if not exp:
            if got_ok == 0:
                passed += 1
            else:
                failures.append(f"{label}: expected url_decode reject (0), got {line!r}")
        else:
            pas = a
            raw = b
            if pas:
                exp_dec = urllib.parse.unquote_to_bytes(raw.replace(b"+", b" "))
            else:
                exp_dec = urllib.parse.unquote_to_bytes(raw)
            if got_ok == 1 and got_dec == exp_dec:
                passed += 1
            else:
                failures.append(f"{label}: url_decode mismatch got=({got_ok},{got_dec!r}) exp={exp_dec!r}")
    elif op == "G":
        parts = line.split(" ")
        if len(parts) != 3 or parts[0] != "OK":
            failures.append(f"{label}: unexpected query line {line!r}")
            continue
        got_ok = int(parts[1])
        got_val = bytes.fromhex(parts[2])
        exp_ok, exp_val = exp
        if bool(got_ok) == exp_ok and (not exp_ok or got_val == exp_val):
            passed += 1
        else:
            failures.append(f"{label}: query mismatch got=({got_ok},{got_val!r}) exp=({exp_ok},{exp_val!r})")
    elif op in ("WH", "WQ", "WS"):
        parts = line.split(" ")
        if len(parts) != 3 or parts[0] != "OK":
            failures.append(f"{label}: unexpected writer line {line!r}")
            continue
        got_ok = int(parts[1])
        got_wire = bytes.fromhex(parts[2])
        if not exp:
            if got_ok == 0:
                passed += 1
                attack_rejected += 1
            else:
                failures.append(f"{label}: expected CRLF/serializer reject (0), got {line!r}")
        else:
            if got_ok == 1 and len(got_wire) > 0:
                if op == "WS":
                    # Differential verify serialized HTTP/1.1 response directly in Python http.client!
                    py_r, py_b = py_parse_resp(got_wire)
                    if py_r.status == a[0] and py_b == a[3]:
                        passed += 1
                    else:
                        failures.append(f"{label}: serialized resp rejected/mismatch in Python http.client: {got_wire!r}")
                else:
                    passed += 1
            else:
                failures.append(f"{label}: expected serializer ok, got {line!r}")

if failures:
    for fl in failures[:20]:
        print("FAIL:", fl, file=sys.stderr)
    print(f"TOTAL FAILURES: {len(failures)} / {len(meta)}", file=sys.stderr)
    sys.exit(1)

print(f"HTTP_E2E_OK total={passed}/{len(meta)} attacks_rejected={attack_rejected}")
"#;

    let py_out = Command::new("python3")
        .arg("-c")
        .arg(py_script)
        .arg(&helper_exe)
        .arg(&work_dir)
        .output()
        .expect("run python3 differential harness");

    let _ = std::fs::remove_dir_all(&work_dir);

    assert!(
        py_out.status.success(),
        "std/http differential test failed!\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&py_out.stdout),
        String::from_utf8_lossy(&py_out.stderr)
    );
    let summary = String::from_utf8_lossy(&py_out.stdout).trim().to_string();
    assert!(
        summary.contains("HTTP_E2E_OK"),
        "missing HTTP_E2E_OK summary: {summary}"
    );
    println!("std_http_e2e: {summary} inline_tests={inline_test_count} ext=0");
}
