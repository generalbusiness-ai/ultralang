use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use ultra_jit::aot::build_aot_executable;

const X86_64_STD_SRC: &str = include_str!("../../../lib/binfmt/x86_64.ultra");
const ELF_STD_SRC: &str = include_str!("../../../lib/binfmt/elf.ultra");

fn read_u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn read_i32_le(buf: &[u8], off: usize) -> i32 {
    i32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn read_u64_le(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

#[derive(Debug)]
struct ParsedElf64 {
    e_entry: u64,
    p_offset: u64,
    p_vaddr: u64,
    p_filesz: u64,
}

fn parse_and_validate_linux_x86_64_elf(bytes: &[u8], label: &str) -> ParsedElf64 {
    assert!(
        bytes.len() >= 120,
        "{label}: ELF64 too small ({} bytes)",
        bytes.len()
    );

    // Elf64_Ehdr: e_ident[0..16]
    assert_eq!(&bytes[0..4], b"\x7fELF", "{label}: bad ELF magic");
    assert_eq!(bytes[4], 2, "{label}: EI_CLASS must be ELFCLASS64 (2)");
    assert_eq!(bytes[5], 1, "{label}: EI_DATA must be ELFDATA2LSB (1)");
    assert_eq!(bytes[6], 1, "{label}: EI_VERSION must be EV_CURRENT (1)");
    assert_eq!(bytes[7], 0, "{label}: EI_OSABI must be ELFOSABI_NONE (0)");
    assert_eq!(&bytes[8..16], &[0u8; 8], "{label}: EI_PAD must be zero");

    // Elf64_Ehdr core fields
    assert_eq!(read_u16_le(bytes, 16), 2, "{label}: e_type != ET_EXEC");
    assert_eq!(
        read_u16_le(bytes, 18),
        62,
        "{label}: e_machine != EM_X86_64 (62)"
    );
    assert_eq!(read_u32_le(bytes, 20), 1, "{label}: e_version != 1");
    let e_entry = read_u64_le(bytes, 24);
    let e_phoff = read_u64_le(bytes, 32);
    let e_shoff = read_u64_le(bytes, 40);
    let e_flags = read_u32_le(bytes, 48);
    let e_ehsize = read_u16_le(bytes, 52);
    let e_phentsize = read_u16_le(bytes, 54);
    let e_phnum = read_u16_le(bytes, 56);
    let e_shentsize = read_u16_le(bytes, 58);
    let e_shnum = read_u16_le(bytes, 60);
    let e_shstrndx = read_u16_le(bytes, 62);

    assert_eq!(e_entry, 0x40_0100, "{label}: unexpected e_entry");
    assert_eq!(e_phoff, 64, "{label}: e_phoff must be 64");
    assert_eq!(e_shoff, 0, "{label}: e_shoff must be 0");
    assert_eq!(e_flags, 0, "{label}: e_flags must be 0");
    assert_eq!(e_ehsize, 64, "{label}: e_ehsize must be 64");
    assert_eq!(e_phentsize, 56, "{label}: e_phentsize must be 56");
    assert_eq!(e_phnum, 1, "{label}: e_phnum must be 1");
    assert_eq!(e_shentsize, 0, "{label}: e_shentsize must be 0");
    assert_eq!(e_shnum, 0, "{label}: e_shnum must be 0");
    assert_eq!(e_shstrndx, 0, "{label}: e_shstrndx must be 0");

    // Elf64_Phdr[0]: PT_LOAD RX
    let ph = e_phoff as usize;
    let p_type = read_u32_le(bytes, ph);
    let p_flags = read_u32_le(bytes, ph + 4);
    let p_offset = read_u64_le(bytes, ph + 8);
    let p_vaddr = read_u64_le(bytes, ph + 16);
    let p_paddr = read_u64_le(bytes, ph + 24);
    let p_filesz = read_u64_le(bytes, ph + 32);
    let p_memsz = read_u64_le(bytes, ph + 40);
    let p_align = read_u64_le(bytes, ph + 48);

    assert_eq!(p_type, 1, "{label}: p_type must be PT_LOAD (1)");
    assert_eq!(p_flags, 5, "{label}: p_flags must be PF_R|PF_X (5)");
    assert_eq!(p_offset, 0, "{label}: p_offset must be 0");
    assert_eq!(p_vaddr, 0x40_0000, "{label}: p_vaddr must be 0x400000");
    assert_eq!(p_paddr, p_vaddr, "{label}: p_paddr must match p_vaddr");
    assert_eq!(
        p_filesz,
        bytes.len() as u64,
        "{label}: p_filesz must match binary size"
    );
    assert_eq!(p_memsz, p_filesz, "{label}: p_memsz must match p_filesz");
    assert_eq!(p_align, 0x1000, "{label}: p_align must be 4 KB (0x1000)");
    assert_eq!(
        p_offset % 4096,
        p_vaddr % 4096,
        "{label}: 4KB page congruence failed"
    );
    assert!(
        e_entry >= p_vaddr && (e_entry - p_vaddr) < p_filesz,
        "{label}: e_entry out of PT_LOAD bounds"
    );

    ParsedElf64 {
        e_entry,
        p_offset,
        p_vaddr,
        p_filesz,
    }
}

#[derive(Debug)]
struct EmulationResult {
    stdout: Vec<u8>,
    exit_code: u64,
    steps: usize,
}

/// Minimal x86-64 Linux ELF64 step-interpreter.
/// Executes from `e_entry`, captures `SYS_write(1, buf, len)` stdout bytes via
/// virtual-to-file address translation, and returns on `SYS_exit_group(status)`.
fn emulate_x86_64_linux_elf(bytes: &[u8], elf: &ParsedElf64) -> EmulationResult {
    let mut regs = [0u64; 16];
    let mut rip = elf.e_entry;
    let mut zf = false;
    let mut sf = false;
    let mut stdout = Vec::new();

    let vaddr_to_off = |va: u64| -> usize {
        assert!(
            va >= elf.p_vaddr && va < elf.p_vaddr + elf.p_filesz,
            "vaddr 0x{va:x} out of PT_LOAD range [0x{:x}, 0x{:x})",
            elf.p_vaddr,
            elf.p_vaddr + elf.p_filesz
        );
        (va - elf.p_vaddr + elf.p_offset) as usize
    };

    for step in 0..10_000 {
        let mut off = vaddr_to_off(rip);
        let mut rex: Option<u8> = None;
        if (bytes[off] & 0xF0) == 0x40 {
            rex = Some(bytes[off]);
            off += 1;
        }
        let rex_w = rex.is_some_and(|r| (r & 0x08) != 0);
        let rex_r = rex.map_or(0usize, |r| usize::from((r & 0x04) != 0) << 3);
        let rex_b = rex.map_or(0usize, |r| usize::from((r & 0x01) != 0) << 3);

        let op = bytes[off];
        off += 1;

        match op {
            // nop
            0x90 => {
                rip = elf.p_vaddr + (off as u64 - elf.p_offset);
            }
            // mov r32, imm32 (zero-extending) or movabs r64, imm64 (when REX.W=1)
            0xB8..=0xBF => {
                let rd = rex_b | usize::from(op - 0xB8);
                if rex_w {
                    regs[rd] = read_u64_le(bytes, off);
                    off += 8;
                } else {
                    regs[rd] = u64::from(read_u32_le(bytes, off));
                    off += 4;
                }
                rip = elf.p_vaddr + (off as u64 - elf.p_offset);
            }
            // mov r/m64, sign-extended imm32 (REX.W C7 /0 id)
            0xC7 => {
                let modrm = bytes[off];
                off += 1;
                let md = modrm >> 6;
                let ext = (modrm >> 3) & 7;
                let rm = rex_b | usize::from(modrm & 7);
                assert!(rex_w && md == 3 && ext == 0, "unsupported C7 modrm=0x{modrm:02x}");
                let imm = i64::from(read_i32_le(bytes, off)) as u64;
                off += 4;
                regs[rm] = imm;
                rip = elf.p_vaddr + (off as u64 - elf.p_offset);
            }
            // lea r64, [rip + rel32] (REX.W 8D ModRM(0, reg, 5) rel32)
            0x8D => {
                let modrm = bytes[off];
                off += 1;
                let md = modrm >> 6;
                let reg = rex_r | usize::from((modrm >> 3) & 7);
                let rm_lo = modrm & 7;
                assert!(
                    rex_w && md == 0 && rm_lo == 5,
                    "expected RIP-relative LEA, got modrm=0x{modrm:02x}"
                );
                let rel32 = i64::from(read_i32_le(bytes, off));
                off += 4;
                let next_rip = elf.p_vaddr + (off as u64 - elf.p_offset);
                regs[reg] = next_rip.wrapping_add_signed(rel32);
                rip = next_rip;
            }
            // mov r/m64, r64 (REX.W 89 /r)
            0x89 => {
                let modrm = bytes[off];
                off += 1;
                assert!(rex_w && (modrm >> 6) == 3, "expected reg-reg MOV");
                let src = rex_r | usize::from((modrm >> 3) & 7);
                let dst = rex_b | usize::from(modrm & 7);
                regs[dst] = regs[src];
                rip = elf.p_vaddr + (off as u64 - elf.p_offset);
            }
            // add r/m64, r64 (REX.W 01 /r)
            0x01 => {
                let modrm = bytes[off];
                off += 1;
                assert!(rex_w && (modrm >> 6) == 3, "expected reg-reg ADD");
                let src = rex_r | usize::from((modrm >> 3) & 7);
                let dst = rex_b | usize::from(modrm & 7);
                let res = regs[dst].wrapping_add(regs[src]);
                regs[dst] = res;
                zf = res == 0;
                sf = (res as i64) < 0;
                rip = elf.p_vaddr + (off as u64 - elf.p_offset);
            }
            // sub r/m64, r64 (REX.W 29 /r)
            0x29 => {
                let modrm = bytes[off];
                off += 1;
                assert!(rex_w && (modrm >> 6) == 3, "expected reg-reg SUB");
                let src = rex_r | usize::from((modrm >> 3) & 7);
                let dst = rex_b | usize::from(modrm & 7);
                let res = regs[dst].wrapping_sub(regs[src]);
                regs[dst] = res;
                zf = res == 0;
                sf = (res as i64) < 0;
                rip = elf.p_vaddr + (off as u64 - elf.p_offset);
            }
            // test r/m64, r64 (REX.W 85 /r)
            0x85 => {
                let modrm = bytes[off];
                off += 1;
                assert!(rex_w && (modrm >> 6) == 3, "expected reg-reg TEST");
                let rhs = rex_r | usize::from((modrm >> 3) & 7);
                let lhs = rex_b | usize::from(modrm & 7);
                let res = regs[lhs] & regs[rhs];
                zf = res == 0;
                sf = (res as i64) < 0;
                rip = elf.p_vaddr + (off as u64 - elf.p_offset);
            }
            // cmp r/m64, r64 (REX.W 39 /r)
            0x39 => {
                let modrm = bytes[off];
                off += 1;
                assert!(rex_w && (modrm >> 6) == 3, "expected reg-reg CMP");
                let rhs = rex_r | usize::from((modrm >> 3) & 7);
                let lhs = rex_b | usize::from(modrm & 7);
                let res = regs[lhs].wrapping_sub(regs[rhs]);
                zf = res == 0;
                sf = (res as i64) < 0;
                rip = elf.p_vaddr + (off as u64 - elf.p_offset);
            }
            // ALU r/m64, imm8 (REX.W 83 /ext ib)
            0x83 => {
                let modrm = bytes[off];
                off += 1;
                assert!(rex_w && (modrm >> 6) == 3, "expected reg imm8 ALU");
                let ext = (modrm >> 3) & 7;
                let dst = rex_b | usize::from(modrm & 7);
                let imm = i64::from(bytes[off] as i8) as u64;
                off += 1;
                let res = match ext {
                    0 => {
                        let r = regs[dst].wrapping_add(imm);
                        regs[dst] = r;
                        r
                    }
                    5 => {
                        let r = regs[dst].wrapping_sub(imm);
                        regs[dst] = r;
                        r
                    }
                    7 => regs[dst].wrapping_sub(imm),
                    _ => panic!("unsupported 0x83 /{ext}"),
                };
                zf = res == 0;
                sf = (res as i64) < 0;
                rip = elf.p_vaddr + (off as u64 - elf.p_offset);
            }
            // jmp rel32 (E9 cd)
            0xE9 => {
                let rel32 = i64::from(read_i32_le(bytes, off));
                off += 4;
                let next_rip = elf.p_vaddr + (off as u64 - elf.p_offset);
                rip = next_rip.wrapping_add_signed(rel32);
            }
            // Two-byte 0x0F opcodes: syscall (`0F 05`), jcc rel32 (`0F 80+cc`)
            0x0F => {
                let op2 = bytes[off];
                off += 1;
                match op2 {
                    // syscall
                    0x05 => {
                        let sysno = regs[0]; // rax
                        match sysno {
                            1 => {
                                // SYS_write(fd=rdi, buf=rsi, count=rdx)
                                assert_eq!(regs[7], 1, "expected stdout fd=1 on SYS_write");
                                let buf_va = regs[6];
                                let count = regs[2] as usize;
                                let buf_off = vaddr_to_off(buf_va);
                                stdout.extend_from_slice(&bytes[buf_off..buf_off + count]);
                                regs[0] = count as u64;
                                rip = elf.p_vaddr + (off as u64 - elf.p_offset);
                            }
                            231 => {
                                // SYS_exit_group(status=rdi)
                                return EmulationResult {
                                    stdout,
                                    exit_code: regs[7],
                                    steps: step + 1,
                                };
                            }
                            other => panic!("unexpected Linux x86-64 syscall {other}"),
                        }
                    }
                    // je/jz rel32
                    0x84 => {
                        let rel32 = i64::from(read_i32_le(bytes, off));
                        off += 4;
                        let next_rip = elf.p_vaddr + (off as u64 - elf.p_offset);
                        rip = if zf {
                            next_rip.wrapping_add_signed(rel32)
                        } else {
                            next_rip
                        };
                    }
                    // jne/jnz rel32
                    0x85 => {
                        let rel32 = i64::from(read_i32_le(bytes, off));
                        off += 4;
                        let next_rip = elf.p_vaddr + (off as u64 - elf.p_offset);
                        rip = if !zf {
                            next_rip.wrapping_add_signed(rel32)
                        } else {
                            next_rip
                        };
                    }
                    other => panic!("unsupported 0F {other:02x} at rip=0x{rip:x} (sf={sf})"),
                }
            }
            other => panic!("unexpected x86-64 opcode 0x{other:02x} at rip=0x{rip:x}"),
        }
    }
    panic!("x86-64 emulation did not reach SYS_exit_group within 10,000 steps");
}

fn find_llvm_tool(name: &str) -> Option<String> {
    let candidates = [
        format!("/opt/homebrew/opt/llvm/bin/{name}"),
        format!("/usr/local/opt/llvm/bin/{name}"),
        name.to_string(),
    ];
    for c in candidates {
        if c.starts_with('/') && Path::new(&c).exists() {
            return Some(c);
        }
        if !c.starts_with('/')
            && Command::new(&c)
                .arg("--version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        {
            return Some(c);
        }
    }
    None
}

/// Disassembles raw x86-64 machine code using `llvm-mc --disassemble` if installed.
fn disassemble_x86_64_with_llvm_mc(code: &[u8]) -> Option<String> {
    let llvm_mc = find_llvm_tool("llvm-mc")?;
    let hex_input: String = code
        .iter()
        .map(|b| format!("0x{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ");

    let mut child = Command::new(llvm_mc)
        .args([
            "--disassemble",
            "--triple=x86_64-unknown-linux-gnu",
            "--output-asm-variant=1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    child
        .stdin
        .as_mut()?
        .write_all(hex_input.as_bytes())
        .ok()?;
    let output = child.wait_with_output().ok()?;
    assert!(
        output.status.success(),
        "llvm-mc disassembly failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("invalid instruction") && !stderr.contains("warning:"),
        "llvm-mc reported invalid x86-64 encoding:\n{stderr}"
    );
    Some(String::from_utf8(output.stdout).expect("utf8 llvm-mc output"))
}

#[test]
fn std_x86_64_zero_cc_linux_hello_and_fib_e2e() {
    let pid = std::process::id();
    let tmp_dir = std::env::temp_dir();
    let driver_exe = tmp_dir.join(format!("ultra_x86_64_driver_{pid}"));
    let hello_exe = tmp_dir.join(format!("ultra_linux_x86_64_hello_{pid}.elf"));
    let fib_exe = tmp_dir.join(format!("ultra_linux_x86_64_fib10_{pid}.elf"));

    let hello_path = hello_exe.to_str().expect("utf8 hello path");
    let fib_path = fib_exe.to_str().expect("utf8 fib path");
    let hello_path_len = hello_path.len();
    let fib_path_len = fib_path.len();

    let driver_src = format!(
        r#"{X86_64_STD_SRC}

io emit_linux_x64_hello_elf (out_path, out_path_len)
  msg = bytes_new 64
  bytes_push msg "hello from linux x86_64 elf\n" 28

  code = bytes_new 64
  disp_off = x64_emit_write_stdout code 0 28
  x64_emit_exit code 42
  data_rel = x64_elf_data_rel_offset (bytes_len code)
  x64_patch_rel32 code disp_off data_rel

  exe = bytes_new 512
  t0 = clock_ns
  sz = elf_build_x86_64_exe code msg exe
  t1 = clock_ns

  if (elf_validate_x86_64 (bytes_ptr exe) sz) != 1
    return -2
  end
  if (file_write out_path out_path_len (bytes_ptr exe) sz) != 0
    return -1
  end

  out = bytes_new 128
  bytes_push out "hello:" 6
  bytes_push_i64 out sz
  bytes_push_u8 out ':'
  bytes_push_i64 out (t1 - t0)
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return sz

io emit_linux_x64_fib10_elf (out_path, out_path_len)
  code = bytes_new 128
  # rax = a = 0, rbx = b = 1, rcx = n = 10
  x64_mov_ri32 code (X64_RAX) 0
  x64_mov_ri32 code (X64_RBX) 1
  x64_mov_ri32 code (X64_RCX) 10

  loop_off = bytes_len code
  x64_test_rr code (X64_RCX) (X64_RCX)
  jz_disp = x64_jcc_rel32 code (X64_CC_E) 0
  x64_mov_rr code (X64_RDX) (X64_RAX)
  x64_add_rr code (X64_RDX) (X64_RBX)
  x64_mov_rr code (X64_RAX) (X64_RBX)
  x64_mov_rr code (X64_RBX) (X64_RDX)
  x64_sub_ri32 code (X64_RCX) 1
  jmp_disp = x64_jmp_rel32 code 0
  x64_patch_rel32 code jmp_disp loop_off

  done_off = bytes_len code
  x64_patch_rel32 code jz_disp done_off
  x64_emit_exit_reg code (X64_RAX)

  exe = bytes_new 512
  t0 = clock_ns
  sz = elf_build_x86_64_exe code 0 exe
  t1 = clock_ns

  if (elf_validate_x86_64 (bytes_ptr exe) sz) != 1
    return -2
  end
  if (file_write out_path out_path_len (bytes_ptr exe) sz) != 0
    return -1
  end

  out = bytes_new 128
  bytes_push out "fib10:" 6
  bytes_push_i64 out sz
  bytes_push_u8 out ':'
  bytes_push_i64 out (t1 - t0)
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return sz

io main ()
  s1 = emit_linux_x64_hello_elf "{hello_path}" {hello_path_len}
  if s1 <= 0
    return 1
  end
  s2 = emit_linux_x64_fib10_elf "{fib_path}" {fib_path_len}
  if s2 <= 0
    return 2
  end
  return 0
"#
    );

    let module = ultra_ir::parse_module(&driver_src).expect("parse std/x86_64 e2e driver");
    assert!(
        module.externs.is_empty(),
        "std/x86_64 must remain 100% pure UltraLang (ext:0)"
    );
    let checked = ultra_check::check_module(module).expect("check std/x86_64 e2e driver");
    build_aot_executable(&checked, &[], &driver_exe).expect("build driver AOT");

    let run = Command::new(&driver_exe)
        .output()
        .expect("run std/x86_64 driver");
    let _ = std::fs::remove_file(&driver_exe);
    assert!(
        run.status.success(),
        "x86_64 driver failed (status={:?}): {}",
        run.status.code(),
        String::from_utf8_lossy(&run.stderr)
    );

    let report = String::from_utf8(run.stdout).expect("utf8 driver stdout");
    let lines: Vec<&str> = report.lines().collect();
    assert_eq!(lines.len(), 2, "expected 2 emission lines, got: {report}");

    let parse_metrics = |line: &str, prefix: &str| -> (usize, u64) {
        let rest = line
            .strip_prefix(prefix)
            .unwrap_or_else(|| panic!("expected prefix {prefix} in `{line}`"));
        let (sz_s, ns_s) = rest.split_once(':').expect("size:ns separator");
        (
            sz_s.parse::<usize>().expect("parse binary size"),
            ns_s.parse::<u64>().expect("parse emission ns"),
        )
    };

    let (hello_sz, hello_ns) = parse_metrics(lines[0], "hello:");
    let (fib_sz, fib_ns) = parse_metrics(lines[1], "fib10:");

    eprintln!(
        "[std/x86_64 e2e] hello={}B ({:.2}us), fib10={}B ({:.2}us)",
        hello_sz,
        hello_ns as f64 / 1000.0,
        fib_sz,
        fib_ns as f64 / 1000.0
    );

    // Compact static ELF64 sizes (~300 B) and sub-100us emission.
    assert_eq!(
        hello_sz, 332,
        "hello ELF64 exact size (256 + align16(36)=48 + 28)"
    );
    assert_eq!(fib_sz, 311, "fib10 ELF64 exact size (256 + 55)");
    assert!(
        hello_ns < 100_000,
        "hello ELF64 emission took {hello_ns}ns (>= 100us)"
    );
    assert!(
        fib_ns < 100_000,
        "fib10 ELF64 emission took {fib_ns}ns (>= 100us)"
    );

    // Read emitted binaries and run full Rust ELF64 structural validation.
    let hello_bytes = std::fs::read(&hello_exe).expect("read hello ELF64");
    let fib_bytes = std::fs::read(&fib_exe).expect("read fib10 ELF64");
    assert_eq!(hello_bytes.len(), hello_sz);
    assert_eq!(fib_bytes.len(), fib_sz);

    let hello_elf = parse_and_validate_linux_x86_64_elf(&hello_bytes, "hello");
    let fib_elf = parse_and_validate_linux_x86_64_elf(&fib_bytes, "fib10");

    // Step-execute BOTH emitted x86-64 Linux ELF64 binaries!
    let hello_res = emulate_x86_64_linux_elf(&hello_bytes, &hello_elf);
    assert_eq!(
        hello_res.stdout, b"hello from linux x86_64 elf\n",
        "hello ELF64 `lea rsi, [rip+rel]` + SYS_write must output exact string"
    );
    assert_eq!(
        hello_res.exit_code, 42,
        "hello ELF64 must exit with status 42"
    );

    let fib_res = emulate_x86_64_linux_elf(&fib_bytes, &fib_elf);
    assert!(fib_res.stdout.is_empty());
    assert_eq!(
        fib_res.exit_code, 55,
        "emulated Linux x86-64 ELF64 fib(10) must exit with 55"
    );
    eprintln!(
        "[x86-64 step-exec] hello: {} steps, stdout={:?}, exit={}; fib10: {} steps, exit={}",
        hello_res.steps,
        String::from_utf8_lossy(&hello_res.stdout),
        hello_res.exit_code,
        fib_res.steps,
        fib_res.exit_code
    );

    // Verify `file` recognizes both as static Linux x86-64 ELF64 executables.
    if let Ok(out) = Command::new("file").arg(&hello_exe).output() {
        assert!(out.status.success(), "`file` command failed on hello ELF64");
        let desc = String::from_utf8_lossy(&out.stdout);
        eprintln!("[file hello] {}", desc.trim());
        assert!(
            desc.contains("ELF 64-bit LSB executable")
                && desc.contains("x86-64")
                && desc.contains("version 1 (SYSV)")
                && desc.contains("statically linked"),
            "unexpected `file` output for hello ELF64: {desc}"
        );
    }
    if let Ok(out) = Command::new("file").arg(&fib_exe).output() {
        assert!(out.status.success(), "`file` command failed on fib10 ELF64");
        let desc = String::from_utf8_lossy(&out.stdout);
        eprintln!("[file fib10] {}", desc.trim());
        assert!(
            desc.contains("ELF 64-bit LSB executable")
                && desc.contains("x86-64")
                && desc.contains("version 1 (SYSV)")
                && desc.contains("statically linked"),
            "unexpected `file` output for fib10 ELF64: {desc}"
        );
    }

    // If `llvm-readelf` is installed, cross-verify ELF header & program header parsing.
    if let Some(readelf) = find_llvm_tool("llvm-readelf") {
        let out = Command::new(&readelf)
            .args(["-h", "-l"])
            .arg(&hello_exe)
            .output()
            .expect("run llvm-readelf");
        assert!(out.status.success(), "llvm-readelf failed");
        let txt = String::from_utf8_lossy(&out.stdout);
        assert!(
            txt.contains("X86-64") && txt.contains("EXEC") && txt.contains("LOAD"),
            "unexpected llvm-readelf output:\n{txt}"
        );
    }

    // If `llvm-mc` is installed, disassemble emitted x86-64 machine code for both binaries!
    if let Some(hello_asm) = disassemble_x86_64_with_llvm_mc(&hello_bytes[0x100..0x100 + 36]) {
        eprintln!("[llvm-mc hello]\n{}", hello_asm.trim());
        assert!(hello_asm.contains("lea\trsi, [rip + 31]"));
        assert!(hello_asm.contains("mov\teax, 231"));
        assert!(hello_asm.contains("mov\tedi, 42"));
        assert!(hello_asm.contains("syscall"));
    }
    if let Some(fib_asm) = disassemble_x86_64_with_llvm_mc(&fib_bytes[0x100..0x100 + 55]) {
        eprintln!("[llvm-mc fib10]\n{}", fib_asm.trim());
        assert!(fib_asm.contains("test\trcx, rcx"));
        assert!(fib_asm.contains("je\t"));
        assert!(fib_asm.contains("add\trdx, rbx"));
        assert!(fib_asm.contains("sub\trcx, 1"));
        assert!(fib_asm.contains("jmp\t"));
        assert!(fib_asm.contains("syscall"));
    }

    let _ = std::fs::remove_file(&hello_exe);
    let _ = std::fs::remove_file(&fib_exe);
}

#[test]
fn std_x86_64_all_instructions_disassembly_verification() {
    let pid = std::process::id();
    let tmp_dir = std::env::temp_dir();
    let driver_exe = tmp_dir.join(format!("ultra_x86_64_isa_driver_{pid}"));
    let code_bin = tmp_dir.join(format!("ultra_x86_64_isa_all_{pid}.bin"));
    let code_path = code_bin.to_str().expect("utf8 path");
    let code_path_len = code_path.len();

    let driver_src = format!(
        r#"{X86_64_STD_SRC}

io main ()
  c = bytes_new 512
  x64_prologue c 32
  x64_mov_rr c (X64_R8) (X64_R15)
  x64_mov_ri64 c (X64_R12) 0x0123456789ABCDEF
  x64_mov_ri32 c (X64_RAX) 42
  x64_mov_ri32 c (X64_R9) -7
  x64_push_r c (X64_R14)
  x64_pop_r c (X64_R14)
  d_lea = x64_lea_rip_rel32 c (X64_RSI) 0
  x64_load_i64 c (X64_RAX) (X64_RSP) 0
  x64_store_i64 c (X64_R12) 8 (X64_R15)
  x64_load_i64 c (X64_R8) (X64_RBP) 0
  x64_load_i64 c (X64_R9) (X64_R13) 0
  x64_load_i64 c (X64_RAX) (X64_RSP) 0x200
  x64_load_u8 c (X64_RAX) (X64_RDI) 3
  x64_store_u8 c (X64_RDI) 0 (X64_RSI)
  x64_load_i32 c (X64_RAX) (X64_RBP) -4
  x64_store_i32 c (X64_R8) 12 (X64_R9)
  x64_add_rr c (X64_RAX) (X64_RBX)
  x64_add_ri32 c (X64_RAX) 0x1000
  x64_sub_rr c (X64_RAX) (X64_RBX)
  x64_sub_ri32 c (X64_RCX) 1
  x64_imul_rr c (X64_R10) (X64_R14)
  x64_cqo c
  x64_idiv_r c (X64_RCX)
  x64_and_rr c (X64_RAX) (X64_RDX)
  x64_or_rr c (X64_RAX) (X64_RDX)
  x64_xor_rr c (X64_RAX) (X64_RAX)
  x64_neg_r c (X64_R11)
  x64_shl_cl c (X64_RAX)
  x64_shr_cl c (X64_R8)
  x64_sar_cl c (X64_R9)
  x64_shl_imm c (X64_RAX) 3
  x64_shr_imm c (X64_R8) 5
  x64_sar_imm c (X64_R9) 7
  x64_cmp_rr c (X64_RDI) (X64_RSI)
  x64_cmp_ri32 c (X64_R8) 10
  x64_test_rr c (X64_RCX) (X64_RCX)
  x64_setcc c (X64_CC_L) (X64_RDI)
  x64_movzx_r8 c (X64_RAX) (X64_RDI)
  x64_cmovcc c (X64_CC_G) (X64_R8) (X64_R9)
  d_jcc = x64_jcc_rel32 c (X64_CC_NE) 0
  d_call = x64_call_rel32 c 0
  d_jmp = x64_jmp_rel32 c 0
  target = bytes_len c
  x64_patch_rel32 c d_lea target
  x64_patch_rel32 c d_jcc target
  x64_patch_rel32 c d_call target
  x64_patch_rel32 c d_jmp target
  x64_nop c
  x64_emit_mmap_anon c 4096
  x64_epilogue c 32
  if (file_write "{code_path}" {code_path_len} (bytes_ptr c) (bytes_len c)) != 0
    return 1
  end
  return 0
"#
    );

    let module = ultra_ir::parse_module(&driver_src).expect("parse ISA driver");
    assert!(module.externs.is_empty());
    let checked = ultra_check::check_module(module).expect("check ISA driver");
    build_aot_executable(&checked, &[], &driver_exe).expect("build ISA driver");

    let run = Command::new(&driver_exe)
        .output()
        .expect("run ISA driver");
    let _ = std::fs::remove_file(&driver_exe);
    assert!(run.status.success(), "ISA driver failed");

    let raw = std::fs::read(&code_bin).expect("read raw x86-64 stream");
    let _ = std::fs::remove_file(&code_bin);
    assert!(raw.len() > 150, "expected full ISA stream, got {}B", raw.len());

    if let Some(asm) = disassemble_x86_64_with_llvm_mc(&raw) {
        eprintln!("[llvm-mc full ISA ({}B)]\n{}", raw.len(), asm.trim());
        for expected in [
            "push\trbp",
            "mov\trbp, rsp",
            "mov\tr8, r15",
            "movabs\tr12, 81985529216486895",
            "mov\trax, qword ptr [rsp]",
            "mov\tqword ptr [r12 + 8], r15",
            "mov\tr8, qword ptr [rbp]",
            "mov\tr9, qword ptr [r13]",
            "mov\trax, qword ptr [rsp + 512]",
            "movzx\trax, byte ptr [rdi + 3]",
            "mov\tbyte ptr [rdi], sil",
            "movsxd\trax, dword ptr [rbp - 4]",
            "mov\tdword ptr [r8 + 12], r9d",
            "imul\tr10, r14",
            "cqo",
            "idiv\trcx",
            "neg\tr11",
            "shl\trax, cl",
            "shr\tr8, cl",
            "sar\tr9, cl",
            "shl\trax, 3",
            "shr\tr8, 5",
            "sar\tr9, 7",
            "setl\tdil",
            "movzx\trax, dil",
            "cmovg\tr8, r9",
            "jne\t",
            "call\t",
            "jmp\t",
            "syscall",
            "pop\trbp",
            "ret",
        ] {
            assert!(
                asm.contains(expected),
                "expected `{expected}` in llvm-mc disassembly:\n{asm}"
            );
        }
    }
}

#[test]
fn std_x86_64_coexists_with_arm64_macho_and_elf_without_symbol_collisions() {
    // Strip `use binfmt/arm64` from std/elf because binfmt/macho already imports std/arm64.
    let elf_body: String = ELF_STD_SRC
        .lines()
        .filter(|line| line.trim() != "use binfmt/arm64")
        .collect::<Vec<_>>()
        .join("\n");
    let combined = format!(
        "use binfmt/macho\n{elf_body}\n{X86_64_STD_SRC}\nio main ()\n  return (x64_elf_code_offset) + (elf_code_offset)\n"
    );
    let module = ultra_ir::parse_module(&combined)
        .expect("std/arm64 + std/macho + std/elf + std/x86_64 must parse with zero collisions");
    assert!(
        module.externs.is_empty(),
        "combined multi-arch stdlib must remain ext:0"
    );
    ultra_check::check_module(module)
        .expect("combined std/arm64 + std/macho + std/elf + std/x86_64 must typecheck cleanly");
}
