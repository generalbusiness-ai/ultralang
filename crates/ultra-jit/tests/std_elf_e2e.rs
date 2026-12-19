use std::process::Command;
use ultra_jit::aot::build_aot_executable;

const ELF_STD_SRC: &str = include_str!("../../../lib/binfmt/elf.ultra");

fn read_u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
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
}

fn parse_and_validate_linux_arm64_elf(bytes: &[u8], label: &str) -> ParsedElf64 {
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

    // Elf64_Ehdr fields
    assert_eq!(read_u16_le(bytes, 16), 2, "{label}: e_type != ET_EXEC");
    assert_eq!(
        read_u16_le(bytes, 18),
        183,
        "{label}: e_machine != EM_AARCH64"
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
    assert_eq!(
        p_align, 0x10000,
        "{label}: p_align must be 64 KB (0x10000) for universal 4KB/64KB Linux kernels"
    );
    assert_eq!(
        p_offset % 4096,
        p_vaddr % 4096,
        "{label}: 4KB page congruence failed"
    );
    assert_eq!(
        p_offset % p_align,
        p_vaddr % p_align,
        "{label}: p_align congruence failed"
    );
    assert!(
        e_entry >= p_vaddr && (e_entry - p_vaddr) + 4 <= p_filesz,
        "{label}: e_entry out of PT_LOAD bounds"
    );

    ParsedElf64 {
        e_entry,
        p_offset,
        p_vaddr,
    }
}

/// Decodes a signed 21-bit PC-relative offset from an AArch64 `ADR Xd, #imm` instruction.
fn decode_adr(insn: u32) -> Option<(u32, i64)> {
    // ADR: op=0 (bit 31), bits[28:24] = 0b10000
    if (insn & 0x9F00_0000) != 0x1000_0000 {
        return None;
    }
    let rd = insn & 0x1F;
    let immlo = ((insn >> 29) & 0x3) as i64;
    let immhi = ((insn >> 5) & 0x7_FFFF) as i64;
    let raw21 = (immhi << 2) | immlo;
    // Sign-extend from 21 bits
    let signed = (raw21 << 43) >> 43;
    Some((rd, signed))
}

/// Minimal AArch64 step-interpreter for the emitted `fib(10)` ELF64 machine code.
/// Executes starting at `e_entry` until `svc #0` with `x8 == 94` (`SYS_exit_group`),
/// returning the exit status in `x0`.
fn emulate_arm64_exit_group(bytes: &[u8], elf: &ParsedElf64) -> u64 {
    let mut regs = [0u64; 32];
    let mut pc = elf.e_entry;

    for _step in 0..10_000 {
        let file_off = (pc - elf.p_vaddr + elf.p_offset) as usize;
        let insn = read_u32_le(bytes, file_off);

        // SVC #0
        if insn == 0xD400_0001 {
            assert_eq!(regs[8], 94, "expected SYS_exit_group (x8=94) on svc #0");
            return regs[0];
        }
        // MOVZ Xd, #imm16, LSL #(hw*16)
        if (insn & 0xFF80_0000) == 0xD280_0000 {
            let rd = (insn & 0x1F) as usize;
            let imm16 = ((insn >> 5) & 0xFFFF) as u64;
            let hw = (insn >> 21) & 0x3;
            regs[rd] = imm16 << (hw * 16);
            pc += 4;
            continue;
        }
        // CBZ Xt, #imm19*4
        if (insn & 0xFF00_0000) == 0xB400_0000 {
            let rt = (insn & 0x1F) as usize;
            let imm19 = ((insn >> 5) & 0x7_FFFF) as i64;
            let rel = ((imm19 << 45) >> 45) * 4;
            if regs[rt] == 0 {
                pc = pc.wrapping_add_signed(rel);
            } else {
                pc += 4;
            }
            continue;
        }
        // ADD Xd, Xn, Xm (shifted register, shift=0)
        if (insn & 0xFFE0_FC00) == 0x8B00_0000 {
            let rd = (insn & 0x1F) as usize;
            let rn = ((insn >> 5) & 0x1F) as usize;
            let rm = ((insn >> 16) & 0x1F) as usize;
            regs[rd] = regs[rn].wrapping_add(regs[rm]);
            pc += 4;
            continue;
        }
        // ORR Xd, XZR, Xm (`MOV Xd, Xm`)
        if (insn & 0xFFE0_FFE0) == 0xAA00_03E0 {
            let rd = (insn & 0x1F) as usize;
            let rm = ((insn >> 16) & 0x1F) as usize;
            regs[rd] = regs[rm];
            pc += 4;
            continue;
        }
        // SUB Xd, Xn, #imm12
        if (insn & 0xFFC0_0000) == 0xD100_0000 {
            let rd = (insn & 0x1F) as usize;
            let rn = ((insn >> 5) & 0x1F) as usize;
            let imm12 = ((insn >> 10) & 0xFFF) as u64;
            regs[rd] = regs[rn].wrapping_sub(imm12);
            pc += 4;
            continue;
        }
        // B #imm26*4
        if (insn & 0xFC00_0000) == 0x1400_0000 {
            let imm26 = (insn & 0x03FF_FFFF) as i64;
            let rel = ((imm26 << 38) >> 38) * 4;
            pc = pc.wrapping_add_signed(rel);
            continue;
        }

        panic!("unexpected AArch64 opcode 0x{insn:08x} at pc=0x{pc:x}");
    }
    panic!("emulation did not reach SYS_exit_group within 10,000 steps");
}

#[test]
fn std_elf_zero_cc_linux_arm64_hello_and_fib_e2e() {
    let pid = std::process::id();
    let tmp_dir = std::env::temp_dir();
    let driver_exe = tmp_dir.join(format!("ultra_elf_driver_{pid}"));
    let hello_exe = tmp_dir.join(format!("ultra_linux_arm64_hello_{pid}.elf"));
    let fib_exe = tmp_dir.join(format!("ultra_linux_arm64_fib10_{pid}.elf"));

    let hello_path = hello_exe.to_str().expect("utf8 hello path");
    let fib_path = fib_exe.to_str().expect("utf8 fib path");
    let hello_path_len = hello_path.len();
    let fib_path_len = fib_path.len();

    let driver_src = format!(
        r#"{ELF_STD_SRC}

io emit_linux_hello_elf (out_path, out_path_len)
  msg = bytes_new 64
  bytes_push msg "hello from linux arm64 elf\n" 27

  code = bytes_new 64
  adr_off = elf_emit_write_stdout code 0 27
  elf_emit_exit code 42
  data_rel = elf_data_rel_offset (bytes_len code)
  elf_patch_adr code adr_off data_rel

  exe = bytes_new 512
  t0 = clock_ns
  sz = elf_build_arm64_exe code msg exe
  t1 = clock_ns

  if (elf_validate_arm64 (bytes_ptr exe) sz) != 1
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

io emit_linux_fib10_elf (out_path, out_path_len)
  code = bytes_new 128
  # x0 = a = 0, x1 = b = 1, x2 = n = 10
  arm64_movz code 0 0 0
  arm64_movz code 1 1 0
  arm64_movz code 2 10 0

  loop_off = bytes_len code
  cbz_off = bytes_len code
  arm64_cbz code 2 0
  arm64_add code 3 0 1
  arm64_mov_reg code 0 1
  arm64_mov_reg code 1 3
  arm64_sub_imm code 2 2 1
  arm64_b code (loop_off - (bytes_len code))

  done_off = bytes_len code
  arm64_patch_cbz code cbz_off 2 done_off
  elf_emit_exit_reg code 0

  exe = bytes_new 512
  t0 = clock_ns
  sz = elf_build_arm64_exe code 0 exe
  t1 = clock_ns

  if (elf_validate_arm64 (bytes_ptr exe) sz) != 1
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
  s1 = emit_linux_hello_elf "{hello_path}" {hello_path_len}
  if s1 <= 0
    return 1
  end
  s2 = emit_linux_fib10_elf "{fib_path}" {fib_path_len}
  if s2 <= 0
    return 2
  end
  return 0
"#
    );

    let module = ultra_ir::parse_module(&driver_src).expect("parse std/elf e2e driver");
    assert!(
        module.externs.is_empty(),
        "std/elf must remain 100% pure UltraLang (ext:0)"
    );
    let checked = ultra_check::check_module(module).expect("check std/elf e2e driver");
    build_aot_executable(&checked, &[], &driver_exe).expect("build driver AOT");

    let run = Command::new(&driver_exe)
        .output()
        .expect("run std/elf driver");
    let _ = std::fs::remove_file(&driver_exe);
    assert!(
        run.status.success(),
        "elf driver failed (status={:?}): {}",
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
        "[std/elf e2e] hello={}B ({:.2}us), fib10={}B ({:.2}us)",
        hello_sz,
        hello_ns as f64 / 1000.0,
        fib_sz,
        fib_ns as f64 / 1000.0
    );

    // Compact static ELF64 sizes (~300 B) and sub-millisecond emission (< 1 ms).
    assert_eq!(hello_sz, 315, "hello ELF64 exact size (256 + 32 + 27)");
    assert_eq!(fib_sz, 300, "fib10 ELF64 exact size (256 + 44)");
    assert!(
        hello_ns < 1_000_000,
        "hello ELF64 emission took {hello_ns}ns (>= 1ms)"
    );
    assert!(
        fib_ns < 1_000_000,
        "fib10 ELF64 emission took {fib_ns}ns (>= 1ms)"
    );

    // Read emitted binaries and run complete Rust ELF64 structural validation.
    let hello_bytes = std::fs::read(&hello_exe).expect("read hello ELF64");
    let fib_bytes = std::fs::read(&fib_exe).expect("read fib10 ELF64");
    assert_eq!(hello_bytes.len(), hello_sz);
    assert_eq!(fib_bytes.len(), fib_sz);

    let hello_elf = parse_and_validate_linux_arm64_elf(&hello_bytes, "hello");
    let fib_elf = parse_and_validate_linux_arm64_elf(&fib_bytes, "fib10");

    // Decode every instruction at e_entry in `hello` and resolve the ADR target into `.rodata`.
    let entry_off = (hello_elf.e_entry - hello_elf.p_vaddr + hello_elf.p_offset) as usize;
    assert_eq!(entry_off, 0x100);
    assert_eq!(read_u32_le(&hello_bytes, entry_off), 0xD280_0020); // movz x0, #1
    let adr_insn = read_u32_le(&hello_bytes, entry_off + 4);
    let (adr_rd, adr_rel) = decode_adr(adr_insn).expect("valid ADR instruction at entry+4");
    assert_eq!(adr_rd, 1, "ADR destination must be x1");
    let adr_vaddr = hello_elf.e_entry + 4;
    let target_vaddr = adr_vaddr.wrapping_add_signed(adr_rel);
    let target_file_off = (target_vaddr - hello_elf.p_vaddr + hello_elf.p_offset) as usize;
    assert_eq!(target_file_off, 0x120, "rodata must be 16-byte aligned");
    assert_eq!(
        &hello_bytes[target_file_off..target_file_off + 27],
        b"hello from linux arm64 elf\n",
        "exact .rodata string bytes at ADR target"
    );
    assert_eq!(read_u32_le(&hello_bytes, entry_off + 8), 0xD280_0362); // movz x2, #27
    assert_eq!(read_u32_le(&hello_bytes, entry_off + 12), 0xD280_0808); // movz x8, #64 (SYS_write)
    assert_eq!(read_u32_le(&hello_bytes, entry_off + 16), 0xD400_0001); // svc #0
    assert_eq!(read_u32_le(&hello_bytes, entry_off + 20), 0xD280_0540); // movz x0, #42
    assert_eq!(read_u32_le(&hello_bytes, entry_off + 24), 0xD280_0BC8); // movz x8, #94 (SYS_exit_group)
    assert_eq!(read_u32_le(&hello_bytes, entry_off + 28), 0xD400_0001); // svc #0

    // Verify `fib10` entry opcodes AND step-execute the emitted AArch64 machine code -> exit 55!
    let fib_entry_off = (fib_elf.e_entry - fib_elf.p_vaddr + fib_elf.p_offset) as usize;
    assert_eq!(fib_entry_off, 0x100);
    assert_eq!(read_u32_le(&fib_bytes, fib_entry_off + 36), 0xD280_0BC8); // movz x8, #94
    assert_eq!(read_u32_le(&fib_bytes, fib_entry_off + 40), 0xD400_0001); // svc #0
    let fib_exit = emulate_arm64_exit_group(&fib_bytes, &fib_elf);
    assert_eq!(
        fib_exit, 55,
        "emulated Linux AArch64 ELF64 fib(10) must exit with 55"
    );

    // If `file` is installed (standard on macOS/Linux), confirm it recognizes both ELF64 binaries.
    if let Ok(out) = Command::new("file").arg(&hello_exe).output() {
        assert!(out.status.success(), "`file` command failed on hello ELF64");
        let desc = String::from_utf8_lossy(&out.stdout);
        eprintln!("[file hello] {}", desc.trim());
        assert!(
            desc.contains("ELF 64-bit LSB executable")
                && desc.contains("ARM aarch64")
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
                && desc.contains("ARM aarch64")
                && desc.contains("version 1 (SYSV)")
                && desc.contains("statically linked"),
            "unexpected `file` output for fib10 ELF64: {desc}"
        );
    }

    let _ = std::fs::remove_file(&hello_exe);
    let _ = std::fs::remove_file(&fib_exe);
}

#[test]
fn std_elf_coexists_with_std_macho_without_symbol_collisions() {
    // Strip the `use binfmt/arm64` line from std/elf because binfmt/macho already imports std/arm64.
    let elf_body: String = ELF_STD_SRC
        .lines()
        .filter(|line| line.trim() != "use binfmt/arm64")
        .collect::<Vec<_>>()
        .join("\n");
    let combined = format!(
        "use binfmt/macho\n{elf_body}\nio main ()\n  return (elf_code_offset)\n"
    );
    let module = ultra_ir::parse_module(&combined)
        .expect("std/macho + std/elf must parse together with zero symbol collisions");
    assert!(
        module.externs.is_empty(),
        "combined std/macho + std/elf must remain ext:0"
    );
    ultra_check::check_module(module).expect("std/macho + std/elf must typecheck cleanly");
}
