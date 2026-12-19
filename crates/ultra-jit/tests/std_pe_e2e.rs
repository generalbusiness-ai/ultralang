use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use cranelift_object::object::read::pe::{Import, PeFile64};
use cranelift_object::object::{Architecture, LittleEndian as LE, Object, ObjectSection, pe};
use ultra_jit::aot::build_aot_executable;

const PE_STD_SRC: &str = include_str!("../../../lib/binfmt/pe.ultra");
const X86_64_STD_SRC: &str = include_str!("../../../lib/binfmt/x86_64.ultra");
const ELF_STD_SRC: &str = include_str!("../../../lib/binfmt/elf.ultra");
const MACHO_STD_SRC: &str = include_str!("../../../lib/binfmt/macho.ultra");
const WASM_STD_SRC: &str = include_str!("../../../lib/binfmt/wasm.ultra");

const DEFAULT_KERNEL32_IMPORTS: [&str; 13] = [
    "ExitProcess",
    "GetStdHandle",
    "WriteFile",
    "ReadFile",
    "CreateFileA",
    "CloseHandle",
    "GetFileSizeEx",
    "GetFileAttributesA",
    "GetCommandLineA",
    "GetEnvironmentVariableA",
    "VirtualAlloc",
    "QueryPerformanceCounter",
    "QueryPerformanceFrequency",
];

fn find_llvm_tool(name: &str) -> Option<String> {
    for candidate in [
        format!("/opt/homebrew/opt/llvm/bin/{name}"),
        format!("/usr/local/opt/llvm/bin/{name}"),
        name.to_string(),
    ] {
        let ok = if candidate.contains('/') {
            Path::new(&candidate).exists()
        } else {
            Command::new(&candidate)
                .arg("--version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        if ok {
            return Some(candidate);
        }
    }
    None
}

fn disassemble_windows_x64_with_llvm_mc(code: &[u8]) -> Option<String> {
    let tool = find_llvm_tool("llvm-mc")?;
    let hex_input = code
        .iter()
        .map(|b| format!("0x{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut child = Command::new(&tool)
        .args([
            "--disassemble",
            "--triple=x86_64-pc-windows-msvc",
            "--output-asm-variant=1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn llvm-mc");
    child
        .stdin
        .as_mut()
        .expect("llvm-mc stdin")
        .write_all(hex_input.as_bytes())
        .expect("write hex stream to llvm-mc");
    let out = child.wait_with_output().expect("wait llvm-mc");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "llvm-mc failed on x86-64 stream:\n{stderr}"
    );
    assert!(
        stderr.trim().is_empty(),
        "llvm-mc emitted disassembly warnings/errors:\n{stderr}"
    );
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn read_i32_le(buf: &[u8], off: usize) -> i32 {
    i32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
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
struct VerifiedPe {
    text_rva: u32,
    text_bytes: Vec<u8>,
    rdata_rva: u32,
    rdata_bytes: Vec<u8>,
    iat_slots: HashMap<u32, String>,
    import_names: Vec<String>,
}

/// Independently parses and validates a Windows x86-64 PE32+ executable using
/// `object::read::pe::PeFile64::parse(&bytes)` and its real `import_table()`.
fn verify_pe64_with_object(
    bytes: &[u8],
    label: &str,
    expected_sections: &[&str],
    expected_dll: &str,
    expected_imports: &[&str],
) -> VerifiedPe {
    let pe = PeFile64::parse(bytes)
        .unwrap_or_else(|e| panic!("{label}: PeFile64::parse failed: {e}"));

    // 1. DOS header
    let dos = pe.dos_header();
    assert_eq!(dos.e_magic.get(LE), pe::IMAGE_DOS_SIGNATURE, "{label}: MZ");
    assert_eq!(dos.e_lfanew.get(LE), 0x80, "{label}: e_lfanew");

    // 2. NT / COFF File Header
    let nt = pe.nt_headers();
    assert_eq!(
        nt.signature.get(LE),
        pe::IMAGE_NT_SIGNATURE,
        "{label}: PE\\0\\0"
    );
    let coff = &nt.file_header;
    assert_eq!(
        coff.machine.get(LE),
        pe::IMAGE_FILE_MACHINE_AMD64,
        "{label}: Machine AMD64"
    );
    assert_eq!(
        usize::from(coff.number_of_sections.get(LE)),
        expected_sections.len(),
        "{label}: NumberOfSections"
    );
    assert_eq!(
        coff.size_of_optional_header.get(LE),
        0x00F0,
        "{label}: SizeOfOptionalHeader"
    );
    assert_eq!(
        coff.characteristics.get(LE),
        pe::IMAGE_FILE_EXECUTABLE_IMAGE | pe::IMAGE_FILE_LARGE_ADDRESS_AWARE,
        "{label}: COFF Characteristics"
    );

    // 3. PE32+ Optional Header
    let opt = &nt.optional_header;
    assert_eq!(
        opt.magic.get(LE),
        pe::IMAGE_NT_OPTIONAL_HDR64_MAGIC,
        "{label}: PE32+ magic"
    );
    assert_eq!(
        opt.image_base.get(LE),
        0x1_4000_0000,
        "{label}: ImageBase"
    );
    assert_eq!(
        opt.section_alignment.get(LE),
        0x1000,
        "{label}: SectionAlignment"
    );
    assert_eq!(
        opt.file_alignment.get(LE),
        0x200,
        "{label}: FileAlignment"
    );
    assert_eq!(
        opt.major_operating_system_version.get(LE),
        6,
        "{label}: MajorOperatingSystemVersion"
    );
    assert_eq!(
        opt.major_subsystem_version.get(LE),
        6,
        "{label}: MajorSubsystemVersion"
    );
    assert_eq!(
        opt.size_of_headers.get(LE),
        0x200,
        "{label}: SizeOfHeaders"
    );
    assert_eq!(
        opt.subsystem.get(LE),
        pe::IMAGE_SUBSYSTEM_WINDOWS_CUI,
        "{label}: Subsystem CUI"
    );
    assert_eq!(
        opt.dll_characteristics.get(LE),
        pe::DllFlags(0x8160),
        "{label}: DllCharacteristics"
    );
    assert_eq!(
        opt.number_of_rva_and_sizes.get(LE),
        16,
        "{label}: NumberOfRvaAndSizes"
    );
    assert_eq!(pe.architecture(), Architecture::X86_64, "{label}: arch");
    assert_eq!(
        pe.entry(),
        0x1_4000_0000 + u64::from(opt.address_of_entry_point.get(LE)),
        "{label}: entry"
    );

    // 4. Sections
    let actual_names: Vec<String> = pe
        .sections()
        .map(|s| s.name().expect("section utf8 name").to_string())
        .collect();
    assert_eq!(
        actual_names, expected_sections,
        "{label}: section names mismatch"
    );

    let sec_table = pe.section_table();
    let text_hdr = sec_table
        .iter()
        .find(|s| s.raw_name() == b".text")
        .expect(".text header");
    assert_eq!(
        text_hdr.characteristics.get(LE),
        pe::SectionFlags(0x6000_0020),
        "{label}: .text characteristics"
    );
    let text_rva = text_hdr.virtual_address.get(LE);
    let text_vsize = text_hdr.virtual_size.get(LE) as usize;
    let text_raw_off = text_hdr.pointer_to_raw_data.get(LE) as usize;
    let text_bytes = bytes[text_raw_off..text_raw_off + text_vsize].to_vec();

    let rdata_hdr = sec_table
        .iter()
        .find(|s| s.raw_name() == b".rdata")
        .expect(".rdata header");
    assert_eq!(
        rdata_hdr.characteristics.get(LE),
        pe::SectionFlags(0x4000_0040),
        "{label}: .rdata characteristics"
    );
    if expected_sections.contains(&".data") {
        let data_hdr = sec_table
            .iter()
            .find(|s| s.raw_name() == b".data")
            .expect(".data header");
        assert_eq!(
            data_hdr.characteristics.get(LE),
            pe::SectionFlags(0xC000_0040),
            "{label}: .data characteristics"
        );
    }
    let rdata_rva = rdata_hdr.virtual_address.get(LE);
    let rdata_vsize = rdata_hdr.virtual_size.get(LE) as usize;
    let rdata_raw_off = rdata_hdr.pointer_to_raw_data.get(LE) as usize;
    let rdata_bytes = bytes[rdata_raw_off..rdata_raw_off + rdata_vsize].to_vec();

    // 5. Real Import Table + IAT parsing via `PeFile64::import_table()`
    let import_table = pe
        .import_table()
        .unwrap_or_else(|e| panic!("{label}: import_table() error: {e}"))
        .unwrap_or_else(|| panic!("{label}: missing import table"));

    let mut descs = import_table
        .descriptors()
        .unwrap_or_else(|e| panic!("{label}: descriptors() error: {e}"));
    let desc = descs
        .next()
        .unwrap_or_else(|e| panic!("{label}: first descriptor error: {e}"))
        .unwrap_or_else(|| panic!("{label}: empty import directory"));
    assert!(
        descs
            .next()
            .expect("second descriptor terminator")
            .is_none(),
        "{label}: expected exactly 1 import descriptor"
    );

    let dll_name = std::str::from_utf8(
        import_table
            .name(desc.name.get(LE))
            .expect("resolve DLL name"),
    )
    .expect("utf8 DLL name");
    assert_eq!(dll_name, expected_dll, "{label}: DLL name mismatch");

    let ilt_rva = desc.original_first_thunk.get(LE);
    let iat_rva = desc.first_thunk.get(LE);

    // Check DataDirectory[12] (IMAGE_DIRECTORY_ENTRY_IAT) matches FirstThunk
    let iat_dir = pe
        .data_directory(pe::IMAGE_DIRECTORY_ENTRY_IAT)
        .expect("IAT data directory");
    assert_eq!(
        iat_dir.virtual_address.get(LE),
        iat_rva,
        "{label}: DataDirectory[12].VirtualAddress != FirstThunk"
    );
    assert_eq!(
        iat_dir.size.get(LE) as usize,
        (expected_imports.len() + 1) * 8,
        "{label}: DataDirectory[12].Size"
    );

    let mut ilt_thunks = import_table.thunks(ilt_rva).expect("ILT thunks");
    let mut iat_thunks = import_table.thunks(iat_rva).expect("IAT thunks");
    let mut iat_slots = HashMap::new();
    let mut import_names = Vec::new();
    let mut slot_idx = 0u32;

    while let Some(ilt_thunk) = ilt_thunks
        .next::<pe::ImageNtHeaders64>()
        .expect("next ILT thunk")
    {
        let iat_thunk = iat_thunks
            .next::<pe::ImageNtHeaders64>()
            .expect("next IAT thunk")
            .expect("IAT shorter than ILT");

        let Import::Name(hint_ilt, name_ilt) = import_table
            .import::<pe::ImageNtHeaders64>(ilt_thunk)
            .expect("parse ILT import")
        else {
            panic!("{label}: unexpected ordinal import in ILT");
        };
        let Import::Name(hint_iat, name_iat) = import_table
            .import::<pe::ImageNtHeaders64>(iat_thunk)
            .expect("parse IAT import")
        else {
            panic!("{label}: unexpected ordinal import in IAT");
        };
        assert_eq!(hint_ilt, 0, "{label}: expected hint 0");
        assert_eq!(hint_iat, 0, "{label}: expected hint 0");
        assert_eq!(name_ilt, name_iat, "{label}: ILT/IAT symbol mismatch");

        let sym = std::str::from_utf8(name_ilt).expect("utf8 symbol").to_string();
        let slot_rva = iat_rva + slot_idx * 8;
        iat_slots.insert(slot_rva, sym.clone());
        import_names.push(sym);
        slot_idx += 1;
    }
    assert!(
        iat_thunks
            .next::<pe::ImageNtHeaders64>()
            .expect("IAT terminator")
            .is_none(),
        "{label}: IAT longer than ILT"
    );
    assert_eq!(
        import_names
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        expected_imports,
        "{label}: imported symbols mismatch"
    );

    VerifiedPe {
        text_rva,
        text_bytes,
        rdata_rva,
        rdata_bytes,
        iat_slots,
        import_names,
    }
}

/// Scans `.text` for every `call qword ptr [rip + disp32]` (`FF 15 <disp32>`)
/// and returns `(insn_rva, target_rva, resolved_symbol_name)` in execution order.
fn resolve_iat_calls_in_text(pe: &VerifiedPe) -> Vec<(u32, u32, String)> {
    let mut hits = Vec::new();
    let mut i = 0usize;
    while i + 6 <= pe.text_bytes.len() {
        if pe.text_bytes[i] == 0xFF && pe.text_bytes[i + 1] == 0x15 {
            let disp = read_i32_le(&pe.text_bytes, i + 2);
            let insn_rva = pe.text_rva + i as u32;
            let next_rip = i64::from(insn_rva) + 6;
            let target_rva = (next_rip + i64::from(disp)) as u32;
            if let Some(sym) = pe.iat_slots.get(&target_rva) {
                hits.push((insn_rva, target_rva, sym.clone()));
                i += 6;
                continue;
            }
        }
        i += 1;
    }
    hits
}

/// Minimal Windows x64 ABI emulator for `hello.exe` & `fib.exe`:
/// executes `.text` starting at `text_rva`, intercepts `call qword ptr [rip + disp32]`
/// into `kernel32.dll` IAT slots, checks Microsoft x64 16-byte stack alignment +
/// 32-byte shadow space at every API call, captures `WriteFile` stdout, and returns
/// the exit code passed to `ExitProcess`.
fn emulate_windows_x64_pe(pe: &VerifiedPe) -> (Vec<u8>, u64) {
    let mut regs = [0u64; 16];
    let mut stack = vec![0u8; 4096];
    let stack_base: u64 = 0x7FFF_0000;
    // Windows entry point RSP is 16n + 8 (return address pushed).
    regs[4] = stack_base + 2048 + 8;

    let mut rip = u64::from(pe.text_rva);
    let mut zf = false;
    let mut stdout = Vec::new();
    const FAKE_STDOUT_HANDLE: u64 = 0x0000_0054;

    for _step in 0..10_000 {
        let off_start = (rip - u64::from(pe.text_rva)) as usize;
        let mut off = off_start;
        let mut rex: Option<u8> = None;
        if (pe.text_bytes[off] & 0xF0) == 0x40 {
            rex = Some(pe.text_bytes[off]);
            off += 1;
        }
        let rex_w = rex.is_some_and(|r| (r & 0x08) != 0);
        let rex_r = rex.map_or(0usize, |r| usize::from((r & 0x04) != 0) << 3);
        let rex_b = rex.map_or(0usize, |r| usize::from((r & 0x01) != 0) << 3);

        let op = pe.text_bytes[off];
        off += 1;

        match op {
            0x90 => {
                rip = u64::from(pe.text_rva) + off as u64;
            }
            // mov r32, imm32 (zero-extended)
            0xB8..=0xBF => {
                let rd = rex_b | usize::from(op - 0xB8);
                regs[rd] = u64::from(read_u32_le(&pe.text_bytes, off));
                off += 4;
                rip = u64::from(pe.text_rva) + off as u64;
            }
            // mov r/m64, sign-extended imm32
            0xC7 => {
                let modrm = pe.text_bytes[off];
                off += 1;
                let rm = rex_b | usize::from(modrm & 7);
                assert!(rex_w && (modrm >> 6) == 3 && ((modrm >> 3) & 7) == 0);
                regs[rm] = i64::from(read_i32_le(&pe.text_bytes, off)) as u64;
                off += 4;
                rip = u64::from(pe.text_rva) + off as u64;
            }
            // lea r64, [rip + rel32]
            0x8D => {
                let modrm = pe.text_bytes[off];
                off += 1;
                let reg = rex_r | usize::from((modrm >> 3) & 7);
                assert!(rex_w && (modrm >> 6) == 0 && (modrm & 7) == 5);
                let disp = i64::from(read_i32_le(&pe.text_bytes, off));
                off += 4;
                let next_rip = u64::from(pe.text_rva) + off as u64;
                regs[reg] = next_rip.wrapping_add_signed(disp);
                rip = next_rip;
            }
            // mov r/m64, r64 (reg-reg or [rsp + disp8])
            0x89 => {
                let modrm = pe.text_bytes[off];
                off += 1;
                let md = modrm >> 6;
                let src = rex_r | usize::from((modrm >> 3) & 7);
                let rm_lo = modrm & 7;
                if md == 3 {
                    let dst = rex_b | usize::from(rm_lo);
                    regs[dst] = regs[src];
                } else if md == 1 && rm_lo == 4 {
                    let sib = pe.text_bytes[off];
                    off += 1;
                    assert_eq!(sib, 0x24, "expected [rsp + disp8]");
                    let disp = i64::from(pe.text_bytes[off] as i8);
                    off += 1;
                    let addr = regs[4].wrapping_add_signed(disp);
                    let idx = (addr - stack_base) as usize;
                    stack[idx..idx + 8].copy_from_slice(&regs[src].to_le_bytes());
                } else {
                    panic!("unsupported 0x89 modrm=0x{modrm:02x}");
                }
                rip = u64::from(pe.text_rva) + off as u64;
            }
            // xor r/m64, r64
            0x31 => {
                let modrm = pe.text_bytes[off];
                off += 1;
                assert!(rex_w && (modrm >> 6) == 3);
                let src = rex_r | usize::from((modrm >> 3) & 7);
                let dst = rex_b | usize::from(modrm & 7);
                regs[dst] ^= regs[src];
                zf = regs[dst] == 0;
                rip = u64::from(pe.text_rva) + off as u64;
            }
            // add r/m64, r64
            0x01 => {
                let modrm = pe.text_bytes[off];
                off += 1;
                assert!(rex_w && (modrm >> 6) == 3);
                let src = rex_r | usize::from((modrm >> 3) & 7);
                let dst = rex_b | usize::from(modrm & 7);
                regs[dst] = regs[dst].wrapping_add(regs[src]);
                zf = regs[dst] == 0;
                rip = u64::from(pe.text_rva) + off as u64;
            }
            // test r/m64, r64
            0x85 => {
                let modrm = pe.text_bytes[off];
                off += 1;
                assert!(rex_w && (modrm >> 6) == 3);
                let rhs = rex_r | usize::from((modrm >> 3) & 7);
                let lhs = rex_b | usize::from(modrm & 7);
                zf = (regs[lhs] & regs[rhs]) == 0;
                rip = u64::from(pe.text_rva) + off as u64;
            }
            // add/sub r/m64, imm8
            0x83 => {
                let modrm = pe.text_bytes[off];
                off += 1;
                assert!(rex_w && (modrm >> 6) == 3);
                let ext = (modrm >> 3) & 7;
                let dst = rex_b | usize::from(modrm & 7);
                let imm = i64::from(pe.text_bytes[off] as i8) as u64;
                off += 1;
                match ext {
                    0 => regs[dst] = regs[dst].wrapping_add(imm),
                    5 => regs[dst] = regs[dst].wrapping_sub(imm),
                    _ => panic!("unsupported 0x83 /{ext}"),
                }
                zf = regs[dst] == 0;
                rip = u64::from(pe.text_rva) + off as u64;
            }
            // je rel32
            0x0F => {
                let op2 = pe.text_bytes[off];
                off += 1;
                assert_eq!(op2, 0x84, "expected JE (0F 84)");
                let rel = i64::from(read_i32_le(&pe.text_bytes, off));
                off += 4;
                let next_rip = u64::from(pe.text_rva) + off as u64;
                rip = if zf {
                    next_rip.wrapping_add_signed(rel)
                } else {
                    next_rip
                };
            }
            // jmp rel32
            0xE9 => {
                let disp = i64::from(read_i32_le(&pe.text_bytes, off));
                off += 4;
                let next_rip = u64::from(pe.text_rva) + off as u64;
                rip = next_rip.wrapping_add_signed(disp);
            }
            // call qword ptr [rip + disp32] (FF 15 <disp32>)
            0xFF => {
                let modrm = pe.text_bytes[off];
                off += 1;
                assert_eq!(modrm, 0x15, "expected call qword ptr [rip + disp32]");
                let disp = i64::from(read_i32_le(&pe.text_bytes, off));
                off += 4;
                let next_rip = u64::from(pe.text_rva) + off as u64;
                let target_rva = next_rip.wrapping_add_signed(disp) as u32;

                // Enforce Microsoft x64 ABI: RSP must be 16-byte aligned BEFORE call!
                assert_eq!(
                    regs[4] % 16,
                    0,
                    "Microsoft x64 ABI violation: RSP=0x{:x} not 16-byte aligned before call",
                    regs[4]
                );

                let sym = pe
                    .iat_slots
                    .get(&target_rva)
                    .unwrap_or_else(|| panic!("call to unknown IAT RVA 0x{target_rva:x}"));
                match sym.as_str() {
                    "GetStdHandle" => {
                        assert_eq!(regs[1] as i32, -11, "expected STD_OUTPUT_HANDLE (-11)");
                        regs[0] = FAKE_STDOUT_HANDLE;
                    }
                    "WriteFile" => {
                        assert_eq!(regs[1], FAKE_STDOUT_HANDLE, "WriteFile hFile");
                        let buf_rva = regs[2] as u32;
                        let len = regs[8] as usize;
                        let written_ptr = regs[9];
                        let overlapped_off = (regs[4] + 0x20 - stack_base) as usize;
                        let overlapped = read_u64_le(&stack, overlapped_off);
                        assert_eq!(overlapped, 0, "WriteFile lpOverlapped must be NULL");
                        let rdata_off = (buf_rva - pe.rdata_rva) as usize;
                        stdout.extend_from_slice(&pe.rdata_bytes[rdata_off..rdata_off + len]);
                        let w_off = (written_ptr - stack_base) as usize;
                        stack[w_off..w_off + 4].copy_from_slice(&(len as u32).to_le_bytes());
                        regs[0] = 1; // TRUE
                    }
                    "ExitProcess" => {
                        return (stdout, regs[1]);
                    }
                    other => panic!("unexpected Win32 API call `{other}`"),
                }
                rip = next_rip;
            }
            _ => panic!("unexpected x86-64 opcode 0x{op:02x} at rip=0x{rip:x}"),
        }
    }
    panic!("Windows PE emulation did not call ExitProcess within 10,000 steps");
}

#[test]
fn std_pe_zero_symbol_collisions_with_all_codegen_and_binary_stdlib() {
    // Strip `use binfmt/x86_64` from std/pe and `use binfmt/arm64` from std/elf because
    // we load all five modules together explicitly in one translation unit.
    let pe_body: String = PE_STD_SRC
        .lines()
        .filter(|line| line.trim() != "use binfmt/x86_64")
        .collect::<Vec<_>>()
        .join("\n");
    let elf_body: String = ELF_STD_SRC
        .lines()
        .filter(|line| line.trim() != "use binfmt/arm64")
        .collect::<Vec<_>>()
        .join("\n");
    let macho_body: String = MACHO_STD_SRC
        .lines()
        .filter(|line| line.trim() != "use binfmt/arm64")
        .collect::<Vec<_>>()
        .join("\n");

    let combined = format!(
        "use binfmt/arm64\n{macho_body}\n{elf_body}\n{X86_64_STD_SRC}\n{WASM_STD_SRC}\n{pe_body}\nio main ()\n  return (PE_MAGIC_PE32PLUS) + (x64_elf_code_offset) + (elf_code_offset)\n"
    );

    let module = ultra_ir::parse_module(&combined).expect(
        "std/pe + std/x86_64 + std/elf + std/macho + std/wasm + std/arm64 must parse with zero collisions",
    );
    assert!(
        module.externs.is_empty(),
        "combined multi-target stdlib must remain ext:0, found externs: {:?}",
        module.externs
    );
    ultra_check::check_module(module).expect(
        "combined std/pe + std/x86_64 + std/elf + std/macho + std/wasm must typecheck cleanly",
    );

    // Also verify standalone std/pe.ultra is strictly ext:0.
    let pe_only = ultra_ir::parse_module(PE_STD_SRC).expect("parse standalone std/pe.ultra");
    assert!(
        pe_only.externs.is_empty(),
        "std/pe.ultra must be ext:0, found: {:?}",
        pe_only.externs
    );
    assert!(
        pe_only.tests.len() >= 8,
        "std/pe.ultra must have >= 8 inline test blocks, found {}",
        pe_only.tests.len()
    );
    ultra_check::check_module(pe_only).expect("standalone std/pe.ultra must typecheck cleanly");
}

#[test]
fn std_pe_aot_emits_verified_windows_pe32plus_executables_e2e() {
    let pid = std::process::id();
    let tmp_dir = std::env::temp_dir();
    let driver_exe = tmp_dir.join(format!("ultra_pe_driver_{pid}"));
    let hello_exe = tmp_dir.join(format!("ultra_win64_hello_{pid}.exe"));
    let fib_exe = tmp_dir.join(format!("ultra_win64_fib10_{pid}.exe"));
    let multi_exe = tmp_dir.join(format!("ultra_win64_multipage_{pid}.exe"));
    let data_exe = tmp_dir.join(format!("ultra_win64_databss_{pid}.exe"));

    let hello_path = hello_exe.to_str().expect("utf8 hello path");
    let fib_path = fib_exe.to_str().expect("utf8 fib path");
    let multi_path = multi_exe.to_str().expect("utf8 multi path");
    let data_path = data_exe.to_str().expect("utf8 data path");

    let driver_src = format!(
        r#"{PE_STD_SRC}

io emit_multi_page_exe (out_exe:bytes)
  code = bytes_new 6000
  for i in 0..4500
    x64_nop code
  end
  x64_sub_ri32 code (X64_RSP) 0x28
  x64_mov_ri32 code (X64_RCX) (PE_STD_OUTPUT_HANDLE)
  # code_len will be > 4096 (single page exceeded -> .rdata at RVA 0x3000)
  slot_gsh = pe_iat_slot_rva_for_code 4600 4500 (PE_IMP_GET_STD_HANDLE)
  slot_ep  = pe_iat_slot_rva_for_code 4600 4500 (PE_IMP_EXIT_PROCESS)
  pe_emit_call_iat code slot_gsh
  x64_xor_rr code (X64_RCX) (X64_RCX)
  pe_emit_call_iat code slot_ep
  x64_add_ri32 code (X64_RSP) 0x28
  x64_ret code

  rodata = bytes_new 4600
  for i in 0..4500
    bytes_push_u8 rodata (0x41 + (i % 26))
  end
  return pe_build_x86_64_exe (bytes_ptr code) (bytes_len code) (bytes_ptr rodata) (bytes_len rodata) 0 (PE_DEFAULT_IMPORTS_MASK) out_exe

io emit_data_bss_exe (out_exe:bytes)
  spec = pe_import_spec_kernel32
  s_exit = pe_import_spec_add spec "ExitProcess" 11
  s_tick = pe_import_spec_add spec "GetTickCount64" 14

  init_data = bytes_new 16
  __pe_u64_le init_data 0x0123456789ABCDEF
  __pe_u64_le init_data 0xFEDCBA9876543210
  pe_import_spec_set_data spec (bytes_ptr init_data) 16 8192

  code = bytes_new 64
  x64_sub_ri32 code (X64_RSP) 0x28
  pe_emit_call_iat code (pe_iat_slot_rva 0 s_tick)
  x64_mov_rr code (X64_RCX) (X64_RAX)
  pe_emit_call_iat code (pe_iat_slot_rva 0 s_exit)
  x64_add_ri32 code (X64_RSP) 0x28
  x64_ret code
  return pe_build_x86_64_with_imports (bytes_ptr code) (bytes_len code) 0 0 0 spec out_exe

io verify_tamper_rejection (valid_exe:bytes, sz)
  if (pe_validate_x86_64 (bytes_ptr valid_exe) sz) != 1
    return 10
  end
  # 1. Corrupt DOS MZ magic
  valid_exe[0] = 'Z'
  if (pe_validate_x86_64 (bytes_ptr valid_exe) sz) != 0
    return 11
  end
  valid_exe[0] = 'M'

  # 2. Corrupt e_lfanew
  valid_exe[0x3C] = 0x10
  if (pe_validate_x86_64 (bytes_ptr valid_exe) sz) != 0
    return 12
  end
  valid_exe[0x3C] = 0x80

  # 3. Corrupt PE signature
  valid_exe[0x81] = 'X'
  if (pe_validate_x86_64 (bytes_ptr valid_exe) sz) != 0
    return 13
  end
  valid_exe[0x81] = 'E'

  # 4. Corrupt COFF Machine (0x8664 -> 0x014C)
  valid_exe[0x84] = 0x4C
  if (pe_validate_x86_64 (bytes_ptr valid_exe) sz) != 0
    return 14
  end
  valid_exe[0x84] = 0x64

  # 5. Corrupt Optional Header magic (0x020B -> 0x010B)
  valid_exe[0x99] = 0x01
  if (pe_validate_x86_64 (bytes_ptr valid_exe) sz) != 0
    return 15
  end
  valid_exe[0x99] = 0x02

  # 6. Corrupt AddressOfEntryPoint outside .text
  orig_ep = valid_exe[0x98 + 17]
  valid_exe[0x98 + 17] = 0x70
  if (pe_validate_x86_64 (bytes_ptr valid_exe) sz) != 0
    return 16
  end
  valid_exe[0x98 + 17] = orig_ep

  # 7. Corrupt Import Directory RVA
  dd = 0x98 + 112
  orig_imp = valid_exe[dd + 9]
  valid_exe[dd + 9] = 0xE0
  if (pe_validate_x86_64 (bytes_ptr valid_exe) sz) != 0
    return 17
  end
  valid_exe[dd + 9] = orig_imp

  # 8. Truncated binary rejected cleanly
  if (pe_validate_x86_64 (bytes_ptr valid_exe) (sz - 1)) != 0
    return 18
  end
  if (pe_validate_x86_64 (bytes_ptr valid_exe) 128) != 0
    return 19
  end
  return 0

io log_metric (tag_ptr, tag_len, sz, ns)
  out = bytes_new 128
  bytes_push out tag_ptr tag_len
  bytes_push_u8 out ':'
  bytes_push_i64 out sz
  bytes_push_u8 out ':'
  bytes_push_i64 out ns
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0

io main ()
  hello = bytes_new 4096
  t0 = clock_ns
  sz_h = pe_build_hello_exe hello
  t1 = clock_ns
  if (pe_validate_x86_64 (bytes_ptr hello) sz_h) != 1
    return 1
  end
  if (file_write "{hello_path}" {hello_path_len} (bytes_ptr hello) sz_h) != 0
    return 2
  end
  log_metric "hello" 5 sz_h (t1 - t0)

  fib = bytes_new 4096
  t2 = clock_ns
  sz_f = pe_build_fib_exit_exe 10 fib
  t3 = clock_ns
  if (pe_validate_x86_64 (bytes_ptr fib) sz_f) != 1
    return 3
  end
  if (file_write "{fib_path}" {fib_path_len} (bytes_ptr fib) sz_f) != 0
    return 4
  end
  log_metric "fib" 3 sz_f (t3 - t2)

  multi = bytes_new 16384
  t4 = clock_ns
  sz_m = emit_multi_page_exe multi
  t5 = clock_ns
  if (pe_validate_x86_64 (bytes_ptr multi) sz_m) != 1
    return 5
  end
  if (file_write "{multi_path}" {multi_path_len} (bytes_ptr multi) sz_m) != 0
    return 6
  end
  log_metric "multi_page" 10 sz_m (t5 - t4)

  databss = bytes_new 4096
  t6 = clock_ns
  sz_d = emit_data_bss_exe databss
  t7 = clock_ns
  if (pe_validate_x86_64 (bytes_ptr databss) sz_d) != 1
    return 7
  end
  if (file_write "{data_path}" {data_path_len} (bytes_ptr databss) sz_d) != 0
    return 8
  end
  log_metric "data_bss" 8 sz_d (t7 - t6)

  tr = verify_tamper_rejection hello sz_h
  if tr != 0
    return tr
  end
  return 0
"#,
        hello_path_len = hello_path.len(),
        fib_path_len = fib_path.len(),
        multi_path_len = multi_path.len(),
        data_path_len = data_path.len(),
    );

    let module = ultra_ir::parse_module(&driver_src).expect("parse PE E2E driver");
    assert!(module.externs.is_empty(), "PE E2E driver must be ext:0");
    let checked = ultra_check::check_module(module).expect("check PE E2E driver");
    build_aot_executable(&checked, &[], &driver_exe).expect("build AOT PE E2E driver");

    let run = Command::new(&driver_exe)
        .output()
        .expect("run AOT PE E2E driver");
    let _ = std::fs::remove_file(&driver_exe);
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        run.status.success(),
        "PE E2E driver failed (code={:?}):\nstdout:\n{stdout}\nstderr:\n{stderr}",
        run.status.code()
    );
    eprintln!("[std/pe AOT build metrics (name:bytes:ns)]\n{}", stdout.trim());

    let hello_bytes = std::fs::read(&hello_exe).expect("read hello.exe");
    let fib_bytes = std::fs::read(&fib_exe).expect("read fib.exe");
    let multi_bytes = std::fs::read(&multi_exe).expect("read multi_page.exe");
    let data_bytes = std::fs::read(&data_exe).expect("read data_bss.exe");

    // 1. Independent Rust `object::read::pe::PeFile64` + real `import_table()` verification
    let hello_pe = verify_pe64_with_object(
        &hello_bytes,
        "hello.exe",
        &[".text", ".rdata"],
        "kernel32.dll",
        &DEFAULT_KERNEL32_IMPORTS,
    );
    let fib_pe = verify_pe64_with_object(
        &fib_bytes,
        "fib.exe",
        &[".text", ".rdata"],
        "kernel32.dll",
        &DEFAULT_KERNEL32_IMPORTS,
    );
    let multi_pe = verify_pe64_with_object(
        &multi_bytes,
        "multi_page.exe",
        &[".text", ".rdata"],
        "kernel32.dll",
        &DEFAULT_KERNEL32_IMPORTS,
    );
    let data_pe = verify_pe64_with_object(
        &data_bytes,
        "data_bss.exe",
        &[".text", ".rdata", ".data"],
        "kernel32.dll",
        &["ExitProcess", "GetTickCount64"],
    );

    assert_eq!(hello_pe.import_names.len(), 13);
    assert_eq!(fib_pe.import_names.len(), 13);
    assert_eq!(multi_pe.import_names.len(), 13);
    assert_eq!(multi_pe.rdata_rva, 0x3000, "multi_page .rdata must start at 0x3000");

    // 2. Verify `llvm-mc --disassemble --triple=x86_64-pc-windows-msvc` (when installed)
    //    AND exact IAT slot landing for EVERY `call qword ptr [rip + ...]`!
    if let Some(hello_asm) = disassemble_windows_x64_with_llvm_mc(&hello_pe.text_bytes) {
        eprintln!("[llvm-mc hello.exe ({} B .text)]\n{}", hello_pe.text_bytes.len(), hello_asm.trim());
        assert!(hello_asm.contains("sub\trsp, 56"));
        assert!(hello_asm.contains("mov\trcx, -11"));
        assert!(hello_asm.contains("lea\trdx, [rip +"));
        assert!(hello_asm.contains("call\tqword ptr [rip +"));
    }
    let hello_calls = resolve_iat_calls_in_text(&hello_pe);
    assert_eq!(
        hello_calls.iter().map(|(_, _, s)| s.as_str()).collect::<Vec<_>>(),
        vec!["GetStdHandle", "WriteFile", "ExitProcess"],
        "hello.exe IAT calls must land exactly on GetStdHandle -> WriteFile -> ExitProcess"
    );

    if let Some(fib_asm) = disassemble_windows_x64_with_llvm_mc(&fib_pe.text_bytes) {
        eprintln!("[llvm-mc fib.exe ({} B .text)]\n{}", fib_pe.text_bytes.len(), fib_asm.trim());
        assert!(fib_asm.contains("sub\trsp, 40"));
        assert!(fib_asm.contains("test\trcx, rcx"));
        assert!(fib_asm.contains("je\t"));
        assert!(fib_asm.contains("call\tqword ptr [rip +"));
    }
    let fib_calls = resolve_iat_calls_in_text(&fib_pe);
    assert_eq!(
        fib_calls.iter().map(|(_, _, s)| s.as_str()).collect::<Vec<_>>(),
        vec!["ExitProcess"],
        "fib.exe IAT call must land exactly on ExitProcess"
    );

    let multi_tail = &multi_pe.text_bytes[4500..];
    if let Some(multi_asm) = disassemble_windows_x64_with_llvm_mc(multi_tail) {
        eprintln!("[llvm-mc multi_page.exe tail ({} B)]\n{}", multi_tail.len(), multi_asm.trim());
        assert!(multi_asm.contains("call\tqword ptr [rip +"));
    }
    let multi_calls = resolve_iat_calls_in_text(&multi_pe);
    assert_eq!(
        multi_calls.iter().map(|(_, _, s)| s.as_str()).collect::<Vec<_>>(),
        vec!["GetStdHandle", "ExitProcess"],
        "multi_page.exe IAT calls must land on GetStdHandle -> ExitProcess at RVA 0x3000+"
    );

    if let Some(data_asm) = disassemble_windows_x64_with_llvm_mc(&data_pe.text_bytes) {
        assert!(data_asm.contains("call\tqword ptr [rip +"));
    }
    let data_calls = resolve_iat_calls_in_text(&data_pe);
    assert_eq!(
        data_calls.iter().map(|(_, _, s)| s.as_str()).collect::<Vec<_>>(),
        vec!["GetTickCount64", "ExitProcess"],
        "data_bss.exe custom IAT calls must land on GetTickCount64 -> ExitProcess"
    );

    // 3. End-to-end Microsoft x64 ABI execution emulation of hello.exe and fib.exe!
    let (hello_out, hello_code) = emulate_windows_x64_pe(&hello_pe);
    assert_eq!(
        hello_out, b"hello from windows pe32+\r\n",
        "hello.exe WriteFile output mismatch"
    );
    assert_eq!(hello_code, 0, "hello.exe ExitProcess status must be 0");

    let (fib_out, fib_code) = emulate_windows_x64_pe(&fib_pe);
    assert!(fib_out.is_empty());
    assert_eq!(fib_code, 55, "fib.exe must exit with fib(10) == 55");

    // 4. Optional host `llvm-readobj --coff-imports` cross-check if installed
    if let Some(readobj) = find_llvm_tool("llvm-readobj") {
        let out = Command::new(&readobj)
            .args(["--file-headers", "--sections", "--coff-imports"])
            .arg(&hello_exe)
            .output()
            .expect("run llvm-readobj");
        assert!(out.status.success(), "llvm-readobj failed on hello.exe");
        let txt = String::from_utf8_lossy(&out.stdout);
        assert!(
            txt.contains("IMAGE_FILE_MACHINE_AMD64"),
            "llvm-readobj missing AMD64 machine:\n{txt}"
        );
        assert!(
            txt.contains("0x20B") || txt.contains("PE32+"),
            "llvm-readobj missing PE32+ magic:\n{txt}"
        );
        assert!(
            txt.contains("Name: kernel32.dll"),
            "llvm-readobj missing kernel32.dll:\n{txt}"
        );
        for sym in DEFAULT_KERNEL32_IMPORTS {
            assert!(
                txt.contains(&format!("Symbol: {sym}")),
                "llvm-readobj missing imported symbol `{sym}`:\n{txt}"
            );
        }
    }

    let _ = std::fs::remove_file(&hello_exe);
    let _ = std::fs::remove_file(&fib_exe);
    let _ = std::fs::remove_file(&multi_exe);
    let _ = std::fs::remove_file(&data_exe);
}
