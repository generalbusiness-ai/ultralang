//! End-to-end tests for UltraTrace (RFD0009):
//! 1. First-class 4-token `probe "name" [a0] [a1]` statement across Rust IR, checker, JIT, and AOT.
//! 2. Zero-`cc` `ultrac` Tier 2 Native OS Profiler Metadata:
//!    - macOS Mach-O `LC_SYMTAB` (`nlist_64` + `_sym` strtab, `nm` symbols, `nm -u` empty, `codesign -v` OK)
//!    - Linux ELF64 `.note.stapsdt` USDT notes (`NT_STAPSDT = 3`, `stapsdt\0`, `provider="ultra"`,
//!      exact architectural `nop` at `loc_vaddr` on `linux-arm64`, `linux-x86_64`, and `linux-riscv64`)
//! 3. Zero-`cc` `ultrac` Tier 1 Zero-SIP Flight Recorder (`--trace` + `ULTRA_TRACE=time|alloc|*.json|*.folded`).

use std::path::PathBuf;

#[test]
fn ultratrace_probe_parse_check_format_hash_jit_and_lib_ext0() {
    // 1. All lib/trace/*.ultra modules parse, typecheck, and stay ext:0 + exhaustive:true.
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for rel in [
        "lib/trace/lib.ultra",
        "lib/trace/recorder.ultra",
        "lib/trace/usdt.ultra",
        "lib/trace/runtime_dump.ultra",
    ] {
        let p = repo.join(rel);
        let src = std::fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", p.display()));
        let module = ultra_ir::parse_module_from_path(&src, &p)
            .unwrap_or_else(|e| panic!("parse failed for {rel}: {e}"));
        assert!(module.externs.is_empty(), "{rel} must remain ext:0");
        let checked = ultra_check::check_module(module)
            .unwrap_or_else(|e| panic!("check failed for {rel}: {e}"));
        let proof = ultra_check::model_check(&checked, ultra_check::ModelCheckConfig::default())
            .unwrap_or_else(|e| panic!("model-check failed for {rel}: {e:?}"));
        assert!(proof.exhaustive, "{rel} model check must be exhaustive");
    }

    // 2. Canonical desugaring & alpha-equivalent BLAKE3 structural hashing:
    //    `probe "tick"` canonicalizes identically to `probe "tick" 0 0`.
    let src_short = "\
io compute (x, y)
  probe \"tick\"
  probe \"step1\" x
  probe \"kv_put\" x y
  probe \"expr\" (x + 1) (y * 2)
  return x + y
end
";
    let src_canon = "\
io compute (x, y)
  probe \"tick\" 0 0
  probe \"step1\" x 0
  probe \"kv_put\" x y
  probe \"expr\" (x + 1) (y * 2)
  return x + y
end
";
    let m_short = ultra_ir::parse_module(src_short).expect("parse short probe forms");
    let m_canon = ultra_ir::parse_module(src_canon).expect("parse canonical probe forms");
    assert_eq!(
        ultra_ir::format_module(&m_short),
        ultra_ir::format_module(&m_canon),
        "0/1-arg probe forms must canonicalize identically to 2-arg form"
    );
    assert_eq!(
        m_short.content_hash(),
        m_canon.content_hash(),
        "BLAKE3 hash must match across canonical probe desugaring"
    );

    // 3. Typecheck + Cranelift JIT compilation + AOT execution: `probe` lowers cleanly with 0 overhead.
    let checked = ultra_check::check_module(m_short).expect("check probe module");
    let hash = checked.module.content_hash();
    let mut jit = ultra_jit::UltraJit::new().expect("init UltraJit");
    let stats = jit
        .compile_module(&checked)
        .expect("JIT compile probe module");
    assert!(stats.newly_compiled_native > 0);
    let compute_fn = jit
        .get_native_io(hash, "compute")
        .expect("JIT compiled pure-io compute");
    let args = [19i64, 23i64];
    let rc = compute_fn(args.as_ptr());
    assert_eq!(rc, 42);

    // 3b. Cranelift AOT executable build & run (works on macOS, Linux, and Windows!).
    let aot_src = "\
io work (a, b)
  probe \"tick\"
  probe \"kv_get\" a
  probe \"kv_put\" a b
  return a + b
end

io main ()
  r = work 19 23
  if r == 42
    return 0
  end
  return 1
end
";
    let aot_mod = ultra_ir::parse_module(aot_src).expect("parse aot probe module");
    let aot_checked = ultra_check::check_module(aot_mod).expect("check aot probe module");
    let aot_bin = std::env::temp_dir().join(format!(
        "ultratrace_aot_probe_{}{}",
        std::process::id(),
        std::env::consts::EXE_SUFFIX
    ));
    ultra_jit::aot::build_aot_executable(&aot_checked, &[], &aot_bin)
        .expect("AOT build probe executable");
    let aot_status = std::process::Command::new(&aot_bin)
        .status()
        .expect("run AOT probe executable");
    let _ = std::fs::remove_file(&aot_bin);
    assert!(aot_status.success(), "AOT probe executable failed: {aot_status:?}");

    // 4. Negative parse & typecheck tests
    for bad in [
        "io f ()\n  probe \"\"\n  return 0\nend\n",
        "io f ()\n  probe 123\n  return 0\nend\n",
        "io f ()\n  probe \"a\" 1 2 3\n  return 0\nend\n",
        "io f ()\n  probe\n  return 0\nend\n",
    ] {
        assert!(
            ultra_ir::parse_module(bad).is_err(),
            "expected parse error for invalid probe:\n{bad}"
        );
    }
    for bad_check in [
        "io f ()\n  probe \"bad_var\" undefined_x\n  return 0\nend\n",
        "io f ()\n  probe \"bad_str\" \"nope\"\n  return 0\nend\n",
    ] {
        let m = ultra_ir::parse_module(bad_check).expect("parse should succeed before typecheck");
        assert!(
            ultra_check::check_module(m).is_err(),
            "expected typecheck error for invalid probe:\n{bad_check}"
        );
    }
}

#[cfg(unix)]
fn read_u16_le(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

#[cfg(unix)]
fn read_u32_le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

#[cfg(unix)]
fn read_u64_le(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
        b[off + 4],
        b[off + 5],
        b[off + 6],
        b[off + 7],
    ])
}

#[cfg(unix)]
#[derive(Debug)]
struct ParsedStapsdtNote {
    loc_vaddr: u64,
    base_vaddr: u64,
    sem_vaddr: u64,
    provider: String,
    name: String,
    args_spec: String,
}

#[cfg(unix)]
fn parse_elf64_stapsdt_notes(elf: &[u8]) -> Vec<ParsedStapsdtNote> {
    assert_eq!(&elf[0..4], b"\x7fELF", "invalid ELF magic");
    let e_shoff = read_u64_le(elf, 40) as usize;
    let e_shentsize = read_u16_le(elf, 58) as usize;
    let e_shnum = read_u16_le(elf, 60) as usize;
    let e_shstrndx = read_u16_le(elf, 62) as usize;
    assert!(e_shoff > 0 && e_shnum >= 3 && e_shentsize == 64, "missing ELF section headers");

    let shstr_hdr = e_shoff + e_shstrndx * e_shentsize;
    let shstr_off = read_u64_le(elf, shstr_hdr + 24) as usize;
    let shstr_sz = read_u64_le(elf, shstr_hdr + 32) as usize;
    let shstr = &elf[shstr_off..shstr_off + shstr_sz];

    let mut note_sec: Option<(usize, usize)> = None;
    for i in 0..e_shnum {
        let sh = e_shoff + i * e_shentsize;
        let name_off = read_u32_le(elf, sh) as usize;
        let sh_type = read_u32_le(elf, sh + 4);
        let end = shstr[name_off..]
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(shstr.len() - name_off);
        let name = std::str::from_utf8(&shstr[name_off..name_off + end]).unwrap();
        if name == ".note.stapsdt" {
            assert_eq!(sh_type, 7, ".note.stapsdt must have SHT_NOTE (7)");
            note_sec = Some((
                read_u64_le(elf, sh + 24) as usize,
                read_u64_le(elf, sh + 32) as usize,
            ));
        }
    }
    let (note_off, note_sz) = note_sec.expect("missing .note.stapsdt section");
    let notes = &elf[note_off..note_off + note_sz];

    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < notes.len() {
        let namesz = read_u32_le(notes, pos) as usize;
        let descsz = read_u32_le(notes, pos + 4) as usize;
        let ntype = read_u32_le(notes, pos + 8);
        assert_eq!(namesz, 8, "stapsdt owner namesz must be 8");
        assert_eq!(ntype, 3, "note type must be NT_STAPSDT (3)");
        assert_eq!(&notes[pos + 12..pos + 20], b"stapsdt\0");

        let desc_off = pos + 20;
        let desc = &notes[desc_off..desc_off + descsz];
        let loc_vaddr = read_u64_le(desc, 0);
        let base_vaddr = read_u64_le(desc, 8);
        let sem_vaddr = read_u64_le(desc, 16);
        let strs: Vec<&str> = desc[24..]
            .split(|&b| b == 0)
            .take(3)
            .map(|s| std::str::from_utf8(s).unwrap())
            .collect();
        assert_eq!(strs.len(), 3, "stapsdt descriptor must have 3 NUL-terminated strings");
        out.push(ParsedStapsdtNote {
            loc_vaddr,
            base_vaddr,
            sem_vaddr,
            provider: strs[0].to_string(),
            name: strs[1].to_string(),
            args_spec: strs[2].to_string(),
        });
        let aligned_desc = (descsz + 3) & !3;
        pos = desc_off + aligned_desc;
    }
    out
}

#[cfg(unix)]
fn parse_macho64_symtab(macho: &[u8]) -> Vec<(String, u64)> {
    assert_eq!(read_u32_le(macho, 0), 0xFEED_FACF, "invalid Mach-O 64 magic");
    let ncmds = read_u32_le(macho, 16) as usize;
    let mut off = 32usize;
    let mut symtab_cmd: Option<(usize, usize, usize, usize)> = None;
    for _ in 0..ncmds {
        let cmd = read_u32_le(macho, off);
        let cmdsize = read_u32_le(macho, off + 4) as usize;
        if cmd == 0x02 {
            // LC_SYMTAB
            symtab_cmd = Some((
                read_u32_le(macho, off + 8) as usize,
                read_u32_le(macho, off + 12) as usize,
                read_u32_le(macho, off + 16) as usize,
                read_u32_le(macho, off + 20) as usize,
            ));
        }
        off += cmdsize;
    }
    let (symoff, nsyms, stroff, strsize) = symtab_cmd.expect("missing LC_SYMTAB in Mach-O");
    assert!(nsyms > 0 && strsize >= 8);
    let strtab = &macho[stroff..stroff + strsize];
    assert_eq!(strtab[0], 0, "Mach-O strtab must begin with NUL");

    let mut syms = Vec::with_capacity(nsyms);
    for i in 0..nsyms {
        let eo = symoff + i * 16;
        let strx = read_u32_le(macho, eo) as usize;
        let n_type = macho[eo + 4];
        let n_sect = macho[eo + 5];
        let n_desc = read_u16_le(macho, eo + 6);
        let n_value = read_u64_le(macho, eo + 8);
        assert_eq!(n_type, 0x0F, "expected N_SECT|N_EXT (0x0F) defined symbol");
        assert_eq!(n_sect, 1, "expected __TEXT,__text section index 1");
        assert_eq!(n_desc, 0);
        let end = strtab[strx..]
            .iter()
            .position(|&b| b == 0)
            .expect("unterminated symtab string");
        let name = std::str::from_utf8(&strtab[strx..strx + end])
            .unwrap()
            .to_string();
        syms.push((name, n_value));
    }
    syms
}

#[cfg(unix)]
#[test]
fn ultratrace_zero_cc_macho_symtab_elf_stapsdt_and_flight_recorder_e2e() {
    use std::process::Command;
    use ultra_jit::aot::build_aot_executable;

    let pid = std::process::id();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tmp = std::env::temp_dir().join(format!("ultratrace_e2e_{pid}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).expect("mkdir tmp");

    let run_cmd = |bin: &PathBuf, args: &[&str], env_kv: Option<(&str, &str)>, empty_path: bool| {
        let mut cmd = Command::new(bin);
        if empty_path {
            cmd.env_clear().env("PATH", "");
        } else {
            cmd.env_remove("ULTRA_TRACE");
        }
        if let Some((k, v)) = env_kv {
            cmd.env(k, v);
        }
        let out = cmd.args(args).output().expect("spawn");
        assert!(
            out.status.success(),
            "cmd {:?} {:?} failed: rc={:?}\nstdout={}\nstderr={}",
            bin,
            args,
            out.status.code(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out
    };

    // Bootstrap S1 -> S2 -> S3 (`S2 == S3` bit-for-bit under PATH="")
    let s1_exe = tmp.join("ultrac_s1");
    let nat_s2 = tmp.join("ultrac_s2");
    let nat_s3 = tmp.join("ultrac_s3");
    let uc_dir = repo.join("examples/ultrac");
    let lib_dir = repo.join("lib");
    let uc_s = uc_dir.to_str().unwrap();
    let lib_s = lib_dir.to_str().unwrap();

    let mut merged = String::new();
    merged.push_str(&std::fs::read_to_string(uc_dir.join("schema.ultra")).unwrap());
    merged.push('\n');
    merged.push_str(&std::fs::read_to_string(uc_dir.join("main.ultra")).unwrap());
    let module = ultra_ir::parse_module_from_path(&merged, &uc_dir.join("main.ultra"))
        .expect("parse examples/ultrac");
    let checked = ultra_check::check_module(module).expect("check examples/ultrac");
    build_aot_executable(&checked, &[], &s1_exe).expect("build ultrac S1");

    run_cmd(
        &s1_exe,
        &["build", "--native", uc_s, "-o", nat_s2.to_str().unwrap(), "--lib-dir", lib_s],
        None,
        false,
    );
    run_cmd(
        &nat_s2,
        &["build", "--native", uc_s, "-o", nat_s3.to_str().unwrap(), "--lib-dir", lib_s],
        None,
        true,
    );
    assert_eq!(
        std::fs::read(&nat_s2).unwrap(),
        std::fs::read(&nat_s3).unwrap(),
        "ultrac S2 != S3 fixed-point mismatch"
    );

    // Sample application with 0-arg, 1-arg, and 2-arg `probe` statements + heap allocations + CPU work
    let app = tmp.join("trace_app.ultra");
    std::fs::write(
        &app,
        "\
io alloc_work (n)
  total = 0
  for i in 0..n
    b = bytes_new 192
    bytes_push b \"ultratrace\"
    total += bytes_len b
  end
  probe \"alloc_done\" n total
  return total
end

io cpu_work (iters)
  acc = 0
  for i in 0..iters
    acc = (acc * 31 + i) & 0xFFFFFF
  end
  probe \"cpu_tick\" iters
  return acc
end

io helper (k)
  probe \"tick\"
  a = alloc_work 10
  c = cpu_work 5000
  probe \"kv_put\" k (a + c)
  return a + c
end

io main ()
  s = 0
  for r in 0..4
    s += helper r
  end
  return 0
end
",
    )
    .unwrap();
    let app_s = app.to_str().unwrap();

    // (A) macOS Mach-O LC_SYMTAB verification (binary structure on all Unix + live `nm`/`codesign` on macOS)
    let mac_bin = tmp.join("trace_app_macos_arm64");
    run_cmd(
        &nat_s3,
        &[
            "build",
            "--native",
            "--target",
            "macos-arm64",
            app_s,
            "-o",
            mac_bin.to_str().unwrap(),
            "--lib-dir",
            lib_s,
        ],
        None,
        true,
    );
    let mac_bytes = std::fs::read(&mac_bin).unwrap();
    let mac_syms = parse_macho64_symtab(&mac_bytes);
    let sym_names: Vec<&str> = mac_syms.iter().map(|(n, _)| n.as_str()).collect();
    for expected in ["__ultra_start", "_alloc_work", "_cpu_work", "_helper", "_main"] {
        assert!(
            sym_names.contains(&expected),
            "Mach-O LC_SYMTAB missing symbol {expected}; got {sym_names:?}"
        );
    }

    #[cfg(target_os = "macos")]
    {
        let cs = Command::new("codesign")
            .args(["-v", "--verbose=4", mac_bin.to_str().unwrap()])
            .output()
            .expect("codesign");
        assert!(
            cs.status.success(),
            "codesign -v failed: {}",
            String::from_utf8_lossy(&cs.stderr)
        );
        let nm_u = Command::new("nm")
            .args(["-u", mac_bin.to_str().unwrap()])
            .output()
            .expect("nm -u");
        assert!(nm_u.status.success());
        assert!(
            String::from_utf8_lossy(&nm_u.stdout).trim().is_empty(),
            "nm -u must be empty (0 undefined symbols), got: {}",
            String::from_utf8_lossy(&nm_u.stdout)
        );
        let nm_out = Command::new("nm")
            .args(["-n", mac_bin.to_str().unwrap()])
            .output()
            .expect("nm -n");
        assert!(nm_out.status.success());
        let nm_txt = String::from_utf8_lossy(&nm_out.stdout);
        assert!(nm_txt.contains(" T _main"), "nm missing _main:\n{nm_txt}");
        assert!(nm_txt.contains(" T _alloc_work"), "nm missing _alloc_work:\n{nm_txt}");
    }

    // (B) Linux ELF64 `.note.stapsdt` USDT verification across ARM64, x86-64, and RISC-V 64
    let linux_targets: [(&str, &[u8], &str, &str); 3] = [
        ("linux-arm64", &[0x1F, 0x20, 0x03, 0xD5], "8@x0", "8@x0 8@x1"),
        ("linux-x86_64", &[0x90], "-8@%rdi", "-8@%rdi -8@%rsi"),
        ("linux-riscv64", &[0x13, 0x00, 0x00, 0x00], "8@a0", "8@a0 8@a1"),
    ];
    for (tgt, nop_bytes, arg1_spec, arg2_spec) in linux_targets {
        let elf_bin = tmp.join(format!("trace_app_{tgt}"));
        run_cmd(
            &nat_s3,
            &[
                "build",
                "--native",
                "--target",
                tgt,
                app_s,
                "-o",
                elf_bin.to_str().unwrap(),
                "--lib-dir",
                lib_s,
            ],
            None,
            true,
        );
        let elf_bytes = std::fs::read(&elf_bin).unwrap();
        let notes = parse_elf64_stapsdt_notes(&elf_bytes);
        assert_eq!(notes.len(), 4, "{tgt} expected 4 USDT probe notes, got {notes:?}");
        for (idx, (exp_name, exp_args)) in [
            ("alloc_done", arg2_spec),
            ("cpu_tick", arg1_spec),
            ("tick", ""),
            ("kv_put", arg2_spec),
        ]
        .iter()
        .enumerate()
        {
            let n = &notes[idx];
            assert_eq!(n.provider, "ultra", "{tgt} provider mismatch");
            assert_eq!(n.name, *exp_name, "{tgt} probe name mismatch");
            assert_eq!(n.args_spec, *exp_args, "{tgt} probe args_spec mismatch");
            assert_eq!(n.base_vaddr, 0x400000);
            assert_eq!(n.sem_vaddr, 0);
            // Verify exact architectural `nop` instruction lives at `loc_vaddr` inside `.text`!
            let file_off = (n.loc_vaddr - n.base_vaddr) as usize;
            assert_eq!(
                &elf_bytes[file_off..file_off + nop_bytes.len()],
                nop_bytes,
                "{tgt} probe {} at vaddr {:#x} did not point at exact architectural NOP",
                n.name,
                n.loc_vaddr
            );
        }
    }

    // Also verify default `ultra:main_enter` note when an app has no explicit `probe` statements
    let plain_app = tmp.join("plain_app.ultra");
    std::fs::write(&plain_app, "io main ()\n  return 0\nend\n").unwrap();
    let plain_elf = tmp.join("plain_linux_arm64");
    run_cmd(
        &nat_s3,
        &[
            "build",
            "--native",
            "--target",
            "linux-arm64",
            plain_app.to_str().unwrap(),
            "-o",
            plain_elf.to_str().unwrap(),
            "--lib-dir",
            lib_s,
        ],
        None,
        true,
    );
    let plain_notes = parse_elf64_stapsdt_notes(&std::fs::read(&plain_elf).unwrap());
    assert_eq!(plain_notes.len(), 1);
    assert_eq!(plain_notes[0].provider, "ultra");
    assert_eq!(plain_notes[0].name, "main_enter");

    // (C) Tier 1 Zero-SIP Flight Recorder (`--trace` + `ULTRA_TRACE=time|alloc|*.json|*.folded`)
    #[cfg(target_arch = "aarch64")]
    {
        let traced_bin = tmp.join("trace_app_traced");
        run_cmd(
            &nat_s3,
            &[
                "build",
                "--native",
                "--trace",
                app_s,
                "-o",
                traced_bin.to_str().unwrap(),
                "--lib-dir",
                lib_s,
            ],
            None,
            true,
        );

        // 1. ULTRA_TRACE unset: clean exit, zero stderr
        let out_off = run_cmd(&traced_bin, &[], None, false);
        assert!(
            out_off.stderr.is_empty(),
            "ULTRA_TRACE unset should produce empty stderr, got: {}",
            String::from_utf8_lossy(&out_off.stderr)
        );

        // 2. ULTRA_TRACE=time: Top-10 Self-Time, Top-10 Allocators, User Probes
        let out_time = run_cmd(&traced_bin, &[], Some(("ULTRA_TRACE", "time")), false);
        let err_time = String::from_utf8_lossy(&out_time.stderr);
        assert!(err_time.contains("Top-10 Self-Time:"), "missing self-time:\n{err_time}");
        assert!(err_time.contains("Top-10 Allocators:"), "missing allocators:\n{err_time}");
        assert!(err_time.contains("User Probes:"), "missing probes:\n{err_time}");
        assert!(err_time.contains("\tcpu_work\t4\t"), "missing cpu_work calls=4:\n{err_time}");
        assert!(err_time.contains("\talloc_work\t4\t8960\t80\t2240"), "missing exact alloc_work bytes:\n{err_time}");
        assert!(err_time.contains("  kv_put\t4\t3\t"), "missing kv_put probe:\n{err_time}");
        assert!(err_time.contains("  tick\t4\t0\t0"), "missing tick probe:\n{err_time}");

        // 3. ULTRA_TRACE=alloc: Allocators first
        let out_alloc = run_cmd(&traced_bin, &[], Some(("ULTRA_TRACE", "alloc")), false);
        let err_alloc = String::from_utf8_lossy(&out_alloc.stderr);
        let pos_a = err_alloc.find("Top-10 Allocators:").expect("allocators section");
        let pos_t = err_alloc.find("Top-10 Self-Time:").expect("self-time section");
        assert!(pos_a < pos_t, "ULTRA_TRACE=alloc should show Top-10 Allocators first");

        // 4. ULTRA_TRACE=/tmp/...json: valid Perfetto / Chrome Trace JSON
        let json_path = tmp.join("trace_out.json");
        run_cmd(
            &traced_bin,
            &[],
            Some(("ULTRA_TRACE", json_path.to_str().unwrap())),
            false,
        );
        let json_str = std::fs::read_to_string(&json_path).expect("read trace_out.json");
        assert!(json_str.starts_with("{\"traceEvents\":["), "bad JSON prefix");
        assert!(json_str.contains("\"cat\":\"fn\""), "missing fn events");
        assert!(json_str.contains("\"cat\":\"alloc\""), "missing alloc events");
        assert!(json_str.contains("\"cat\":\"probe\""), "missing probe events");
        assert!(json_str.contains("\"name\":\"kv_put\""), "missing kv_put event");
        let py = Command::new("python3")
            .args(["-m", "json.tool", json_path.to_str().unwrap()])
            .output();
        if let Ok(py_out) = py {
            assert!(
                py_out.status.success(),
                "python3 -m json.tool failed: {}",
                String::from_utf8_lossy(&py_out.stderr)
            );
        }

        // 5. ULTRA_TRACE=/tmp/...folded: valid Folded FlameGraph stacks
        let folded_path = tmp.join("trace_out.folded");
        run_cmd(
            &traced_bin,
            &[],
            Some(("ULTRA_TRACE", folded_path.to_str().unwrap())),
            false,
        );
        let folded_str = std::fs::read_to_string(&folded_path).expect("read trace_out.folded");
        assert!(
            folded_str.contains("main;helper;alloc_work "),
            "missing folded stack main;helper;alloc_work:\n{folded_str}"
        );
        assert!(
            folded_str.contains("main;helper;cpu_work "),
            "missing folded stack main;helper;cpu_work:\n{folded_str}"
        );
        for line in folded_str.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            assert_eq!(parts.len(), 2, "invalid folded line: {line}");
            let weight: i64 = parts[1].parse().expect("folded weight must be integer");
            assert!(weight > 0, "folded weight must be > 0: {line}");
        }
    }

    let _ = std::fs::remove_dir_all(&tmp);
}
