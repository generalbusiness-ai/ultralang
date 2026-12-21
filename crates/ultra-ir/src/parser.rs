use crate::io_parser;
use crate::{
    Arg, BinOp, CmpOp, CountTarget, Dim, FnDef, Interval, InvDef, InvKind, IoArg, IoDef, IoExpr,
    IoStmt, Module, NominalId, Op, ProtoTy, ProtocolDef, ProtocolField, ProtocolVariant, QueueDef,
    RegDef, RegRhs, RelDef, StateSchema, TableDef, TxDef, TxOp, TxParam, Ty, UnOp, ValRef,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Built-in pure-UltraLang libraries (`use <pkg>` / `use <pkg>/<submod>`).
/// Embedded at compile time as fallback so standalone `ultra` binaries work outside any repo.
pub const BUILTIN_LIBS: &[(&str, &str)] = &[
    ("actor", include_str!("../../../lib/actor/lib.ultra")),
    ("actor/actor", include_str!("../../../lib/actor/actor.ultra")),
    (
        "actor/dynamic_sup",
        include_str!("../../../lib/actor/dynamic_sup.ultra"),
    ),
    ("actor/link", include_str!("../../../lib/actor/link.ultra")),
    (
        "actor/mailbox",
        include_str!("../../../lib/actor/mailbox.ultra"),
    ),
    (
        "actor/mt_runtime",
        include_str!("../../../lib/actor/mt_runtime.ultra"),
    ),
    (
        "actor/registry",
        include_str!("../../../lib/actor/registry.ultra"),
    ),
    (
        "actor/supervise",
        include_str!("../../../lib/actor/supervise.ultra"),
    ),
    ("binfmt", include_str!("../../../lib/binfmt/lib.ultra")),
    (
        "binfmt/arm64",
        include_str!("../../../lib/binfmt/arm64.ultra"),
    ),
    ("binfmt/elf", include_str!("../../../lib/binfmt/elf.ultra")),
    (
        "binfmt/fat_macho",
        include_str!("../../../lib/binfmt/fat_macho.ultra"),
    ),
    (
        "binfmt/macho",
        include_str!("../../../lib/binfmt/macho.ultra"),
    ),
    ("binfmt/pe", include_str!("../../../lib/binfmt/pe.ultra")),
    (
        "binfmt/riscv64",
        include_str!("../../../lib/binfmt/riscv64.ultra"),
    ),
    (
        "binfmt/wasm",
        include_str!("../../../lib/binfmt/wasm.ultra"),
    ),
    (
        "binfmt/x86_64",
        include_str!("../../../lib/binfmt/x86_64.ultra"),
    ),
    ("compiler", include_str!("../../../lib/compiler/lib.ultra")),
    (
        "compiler/arm64",
        include_str!("../../../lib/compiler/arm64.ultra"),
    ),
    (
        "compiler/c99",
        include_str!("../../../lib/compiler/c99.ultra"),
    ),
    (
        "compiler/ir",
        include_str!("../../../lib/compiler/ir.ultra"),
    ),
    (
        "compiler/macos_x86_64",
        include_str!("../../../lib/compiler/macos_x86_64.ultra"),
    ),
    (
        "compiler/native_execv",
        include_str!("../../../lib/compiler/native_execv.ultra"),
    ),
    (
        "compiler/native_temp_artifact",
        include_str!("../../../lib/compiler/native_temp_artifact.ultra"),
    ),
    (
        "compiler/riscv64",
        include_str!("../../../lib/compiler/riscv64.ultra"),
    ),
    (
        "compiler/wasm",
        include_str!("../../../lib/compiler/wasm.ultra"),
    ),
    (
        "compiler/win_arm64",
        include_str!("../../../lib/compiler/win_arm64.ultra"),
    ),
    (
        "compiler/x86_64",
        include_str!("../../../lib/compiler/x86_64.ultra"),
    ),
    ("crypto", include_str!("../../../lib/crypto/lib.ultra")),
    (
        "crypto/blake3",
        include_str!("../../../lib/crypto/blake3.ultra"),
    ),
    (
        "crypto/hmac",
        include_str!("../../../lib/crypto/hmac.ultra"),
    ),
    ("crypto/md5", include_str!("../../../lib/crypto/md5.ultra")),
    (
        "crypto/sha1",
        include_str!("../../../lib/crypto/sha1.ultra"),
    ),
    (
        "crypto/sha256",
        include_str!("../../../lib/crypto/sha256.ultra"),
    ),
    (
        "crypto/sha512",
        include_str!("../../../lib/crypto/sha512.ultra"),
    ),
    ("encoding", include_str!("../../../lib/encoding/lib.ultra")),
    (
        "encoding/base64",
        include_str!("../../../lib/encoding/base64.ultra"),
    ),
    (
        "encoding/hex",
        include_str!("../../../lib/encoding/hex.ultra"),
    ),
    (
        "encoding/zlib",
        include_str!("../../../lib/encoding/zlib.ultra"),
    ),
    ("fiber", include_str!("../../../lib/fiber/lib.ultra")),
    ("fiber/dst", include_str!("../../../lib/fiber/dst.ultra")),
    ("fiber/sched", include_str!("../../../lib/fiber/sched.ultra")),
    ("std", include_str!("../../../lib/std/lib.ultra")),
    ("std/bytes", include_str!("../../../lib/std/bytes.ultra")),
    (
        "std/checker",
        include_str!("../../../lib/std/checker.ultra"),
    ),
    ("std/csv", include_str!("../../../lib/std/csv.ultra")),
    ("std/dst", include_str!("../../../lib/std/dst.ultra")),
    (
        "std/float64",
        include_str!("../../../lib/std/float64.ultra"),
    ),
    ("std/fmt", include_str!("../../../lib/std/fmt.ultra")),
    ("std/glob", include_str!("../../../lib/std/glob.ultra")),
    ("std/json", include_str!("../../../lib/std/json.ultra")),
    ("std/live", include_str!("../../../lib/std/live.ultra")),
    ("std/math", include_str!("../../../lib/std/math.ultra")),
    ("std/oracle", include_str!("../../../lib/std/oracle.ultra")),
    ("std/parse", include_str!("../../../lib/std/parse.ultra")),
    ("std/pull", include_str!("../../../lib/std/pull.ultra")),
    ("std/regex", include_str!("../../../lib/std/regex.ultra")),
    ("std/sort", include_str!("../../../lib/std/sort.ultra")),
    ("std/str", include_str!("../../../lib/std/str.ultra")),
    ("std/utf8", include_str!("../../../lib/std/utf8.ultra")),
    ("web", include_str!("../../../lib/web/lib.ultra")),
    ("web/html", include_str!("../../../lib/web/html.ultra")),
    ("web/http", include_str!("../../../lib/web/http/lib.ultra")),
    (
        "web/http/chunked",
        include_str!("../../../lib/web/http/chunked.ultra"),
    ),
    (
        "web/http/errors",
        include_str!("../../../lib/web/http/errors.ultra"),
    ),
    (
        "web/http/parser",
        include_str!("../../../lib/web/http/parser.ultra"),
    ),
    (
        "web/http/url",
        include_str!("../../../lib/web/http/url.ultra"),
    ),
];

/// Compatibility alias for `BUILTIN_LIBS`.
pub const STD_MODULES: &[(&str, &str)] = BUILTIN_LIBS;

fn is_std_dir_lib(key: &str) -> bool {
    matches!(
        key,
        "std"
            | "web"
            | "web/http"
            | "crypto"
            | "encoding"
            | "binfmt"
            | "compiler"
            | "fiber"
            | "actor"
    )
}

fn std_virtual_dir(key: &str) -> &str {
    if is_std_dir_lib(key) {
        key
    } else {
        key.rsplit_once('/').map_or(key, |(d, _)| d)
    }
}

fn legacy_std_alias(key: &str) -> Option<&'static str> {
    Some(match key {
        "std/html" => "web/html",
        "std/http" | "std/net" | "std/net/http" => "web/http",
        "std/net/http/chunked" => "web/http/chunked",
        "std/net/http/errors" => "web/http/errors",
        "std/net/http/parser" => "web/http/parser",
        "std/net/http/url" => "web/http/url",
        "std/blake3" => "crypto/blake3",
        "std/crypto" => "crypto",
        "std/crypto/hmac" => "crypto/hmac",
        "std/crypto/md5" => "crypto/md5",
        "std/crypto/sha1" => "crypto/sha1",
        "std/crypto/sha256" => "crypto/sha256",
        "std/crypto/sha512" => "crypto/sha512",
        "std/encoding" => "encoding",
        "std/encoding/base64" | "std/base64" => "encoding/base64",
        "std/encoding/hex" => "encoding/hex",
        "std/zlib" => "encoding/zlib",
        "std/arm64" => "binfmt/arm64",
        "std/elf" => "binfmt/elf",
        "std/macho" => "binfmt/macho",
        "std/pe" => "binfmt/pe",
        "std/wasm" => "binfmt/wasm",
        "std/x86_64" => "binfmt/x86_64",
        "std/compiler" | "std/ultra" => "compiler",
        "std/compiler/arm64" => "compiler/arm64",
        "std/compiler/c99" => "compiler/c99",
        "std/compiler/ir" => "compiler/ir",
        "std/compiler/wasm" => "compiler/wasm",
        "std/compiler/x86_64" => "compiler/x86_64",
        _ => return None,
    })
}

fn canonicalize_std_key(raw: &str) -> String {
    let trimmed = raw.strip_suffix(".ultra").unwrap_or(raw);
    let trimmed = trimmed.trim_end_matches('/');
    let stripped = trimmed.strip_suffix("/lib").unwrap_or(trimmed);
    if let Some(mapped) = legacy_std_alias(stripped) {
        mapped.to_string()
    } else {
        stripped.to_string()
    }
}

fn lookup_std_module(name: &str) -> Option<(&'static str, &'static str)> {
    let canon = canonicalize_std_key(name);
    BUILTIN_LIBS
        .iter()
        .find(|(k, _)| *k == canon)
        .map(|(k, src)| (*k, *src))
}

fn resolve_std_relative(base_vdir: &str, rel: &str) -> Option<(&'static str, &'static str)> {
    let mut segs: Vec<&str> = base_vdir.split('/').filter(|s| !s.is_empty()).collect();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                segs.pop()?;
            }
            other => segs.push(other),
        }
    }
    let joined = segs.join("/");
    lookup_std_module(&joined)
}

fn available_std_modules() -> String {
    BUILTIN_LIBS
        .iter()
        .map(|(k, _)| *k)
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("line {line}: {message}")]
pub struct ParseError {
    pub line: usize,
    pub message: String,
}

impl ParseError {
    fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

enum Section {
    None,
    State(StateSchema),
    Const(String, Vec<i64>),
    Struct(String, Vec<(String, crate::FieldTy)>),
    Protocol(String, Vec<ProtocolVariant>),
    Fn(FnDef, HashMap<String, ValRef>),
    Tx(TxDef, HashMap<String, ValRef>),
    Inv(String),
    Io(IoDef, Vec<(usize, String)>, usize, bool),
}

/// Shared module DAG loader state for diamond deduplication and cycle detection across
/// nested `use` graphs and multi-file directories.
#[derive(Debug, Default)]
pub struct ModuleGraph {
    /// Active DFS stack of `(canonical_id, display_label)` for exact cycle diagnostics.
    visiting: Vec<(String, String)>,
    /// Fully loaded canonical module IDs mapped to their publicly exported symbol names.
    loaded: HashMap<String, HashSet<String>>,
}

impl ModuleGraph {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns true if a file path has already been loaded into this graph.
    pub fn contains_file(&self, path: &Path) -> bool {
        let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let id = format!("file:{}", canon.display());
        self.loaded.contains_key(&id)
    }
}

#[derive(Debug, Clone)]
enum ModuleOrigin {
    Memory { id: String, label: String },
    Std { key: &'static str, vdir: &'static str },
    File { canon: PathBuf, base_dir: PathBuf, label: String },
}

impl ModuleOrigin {
    fn canonical_id(&self) -> String {
        match self {
            Self::Memory { id, .. } => id.clone(),
            Self::Std { key, .. } => format!("std:{key}"),
            Self::File { canon, .. } => format!("file:{}", canon.display()),
        }
    }

    fn display_label(&self) -> String {
        match self {
            Self::Memory { label, .. } => label.clone(),
            Self::Std { key, .. } => (*key).to_string(),
            Self::File { label, .. } => label.clone(),
        }
    }
}

struct UseDirective {
    line: usize,
    raw_path: String,
    alias: Option<String>,
}

struct ScannedHeaders {
    uses: Vec<UseDirective>,
    exports: Option<Vec<(usize, String)>>,
}

fn is_valid_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_file_private_name(name: &str) -> bool {
    name.starts_with('_') && !name.starts_with("__")
}

fn module_mangle_prefix(canonical_id: &str) -> String {
    let h = blake3::hash(canonical_id.as_bytes());
    let b = h.as_bytes();
    format!("__m{:02x}{:02x}{:02x}{:02x}__", b[0], b[1], b[2], b[3])
}

/// 1-pass top-level scanner for `use` edges and optional `export` whitelists.
/// Skips function/io/test bodies without parsing statements so module DAG edges
/// are discovered in a single linear pass.
fn scan_module_headers(src: &str) -> Result<ScannedHeaders, ParseError> {
    let mut uses = Vec::new();
    let mut exports: Option<Vec<(usize, String)>> = None;
    let mut seen_aliases: HashSet<String> = HashSet::new();
    let mut in_io = false;
    let mut io_depth = 0usize;
    let mut in_const = false;
    let mut in_struct = false;
    let mut in_protocol = false;

    for (idx, raw_line) in src.lines().enumerate() {
        let line_no = idx + 1;
        if in_io {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
                continue;
            }
            let mut ws = trimmed.split_whitespace();
            let first = ws.next().unwrap_or("");
            let is_assign = ws.next().is_some_and(is_assign_op);
            if io_depth == 0
                && !is_assign
                && matches!(
                    first,
                    "end"
                        | "state"
                        | "const"
                        | "lut"
                        | "struct"
                        | "protocol"
                        | "fn"
                        | "tx"
                        | "inv"
                        | "io"
                        | "test"
                        | "fiber"
                        | "extern"
                        | "ext"
                        | "use"
                        | "export"
                )
            {
                in_io = false;
                if first == "end" {
                    continue;
                }
            } else {
                let code_part = strip_comment(trimmed).trim();
                for sub in split_semicolon_top(code_part) {
                    let s = sub.trim();
                    if s.is_empty() {
                        continue;
                    }
                    let mut sws = s.split_whitespace();
                    let sf = sws.next().unwrap_or("");
                    let s_assign = sws.next().is_some_and(is_assign_op);
                    let is_inline_if = sf == "if"
                        && s.split_whitespace().last() == Some("end")
                        && s.split_whitespace().any(|t| t == "then");
                    if !s_assign
                        && !is_inline_if
                        && matches!(
                            sf,
                            "while"
                                | "if"
                                | "for"
                                | "for_range"
                                | "for_tbl"
                                | "for_lines"
                                | "for_split"
                                | "for_runs"
                                | "match"
                                | "pmatch"
                        )
                    {
                        io_depth += 1;
                    } else if !s_assign && sf == "end" {
                        io_depth = io_depth.saturating_sub(1);
                    }
                }
                continue;
            }
        }

        let line = strip_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if in_const {
            if line.contains(']') {
                in_const = false;
            }
            continue;
        }
        let mut ws = line.split_whitespace();
        let first = ws.next().unwrap_or("");
        let is_assign = ws.next().is_some_and(is_assign_op);
        if in_struct {
            if first == "end" {
                in_struct = false;
                continue;
            }
            if !is_assign
                && matches!(
                    first,
                    "state"
                        | "const"
                        | "lut"
                        | "struct"
                        | "protocol"
                        | "fn"
                        | "tx"
                        | "inv"
                        | "io"
                        | "test"
                        | "fiber"
                        | "extern"
                        | "ext"
                        | "use"
                        | "export"
                )
            {
                in_struct = false;
            } else {
                continue;
            }
        }
        if in_protocol {
            if first == "end" {
                in_protocol = false;
                continue;
            }
            if !is_assign
                && matches!(
                    first,
                    "state"
                        | "const"
                        | "lut"
                        | "struct"
                        | "protocol"
                        | "fn"
                        | "tx"
                        | "inv"
                        | "io"
                        | "test"
                        | "fiber"
                        | "extern"
                        | "ext"
                        | "use"
                        | "export"
                )
            {
                in_protocol = false;
            } else {
                continue;
            }
        }
        if is_assign {
            continue;
        }
        match first {
            "io" | "test" | "fiber" => {
                in_io = true;
                io_depth = 0;
            }
            "const" => {
                if !line.contains(']') {
                    in_const = true;
                }
            }
            "struct" => {
                if !line.contains('(') {
                    in_struct = true;
                }
            }
            "protocol" => {
                in_protocol = true;
            }
            "use" => {
                let parts: Vec<&str> = line.split_whitespace().collect();
                match parts.as_slice() {
                    ["use", path] => {
                        uses.push(UseDirective {
                            line: line_no,
                            raw_path: (*path).to_string(),
                            alias: None,
                        });
                    }
                    ["use", path, "as", alias] => {
                        if !is_valid_ident(alias) {
                            return Err(ParseError::new(
                                line_no,
                                format!("invalid module alias `{alias}` in `use` directive"),
                            ));
                        }
                        if !seen_aliases.insert((*alias).to_string()) {
                            return Err(ParseError::new(
                                line_no,
                                format!("duplicate module alias `{alias}` in same file"),
                            ));
                        }
                        uses.push(UseDirective {
                            line: line_no,
                            raw_path: (*path).to_string(),
                            alias: Some((*alias).to_string()),
                        });
                    }
                    _ => {
                        return Err(ParseError::new(
                            line_no,
                            format!(
                                "expected: use <path> [as <alias>] (stdlib: {})",
                                available_std_modules()
                            ),
                        ));
                    }
                }
            }
            "export" => {
                let rest = line.strip_prefix("export").unwrap_or("").trim();
                let mut names = Vec::new();
                for tok in rest.split(|c: char| c.is_whitespace() || c == ',') {
                    let t = tok.trim();
                    if t.is_empty() {
                        continue;
                    }
                    if !is_valid_ident(t) {
                        return Err(ParseError::new(
                            line_no,
                            format!("invalid symbol `{t}` in `export` directive"),
                        ));
                    }
                    names.push((line_no, t.to_string()));
                }
                if names.is_empty() {
                    return Err(ParseError::new(
                        line_no,
                        "expected: export <sym1> [sym2 ...]",
                    ));
                }
                exports.get_or_insert_with(Vec::new).extend(names);
            }
            _ => {}
        }
    }

    Ok(ScannedHeaders { uses, exports })
}

struct ResolvedTarget {
    origin: ModuleOrigin,
    src: String,
}

fn is_relative_import(raw_path: &str) -> bool {
    raw_path.starts_with("./")
        || raw_path.starts_with("../")
        || raw_path == "."
        || raw_path == ".."
        || raw_path.starts_with('/')
}

fn try_resolve_in_root(
    root: &Path,
    raw_path: &str,
    line_no: usize,
) -> Result<Option<ResolvedTarget>, ParseError> {
    let resolved = if raw_path.ends_with(".ultra") {
        let p = root.join(raw_path);
        if !p.is_file() {
            return Ok(None);
        }
        p
    } else {
        let clean = raw_path.trim_end_matches('/');
        let file_cand = root.join(format!("{clean}.ultra"));
        let lib_cand = root.join(clean).join("lib.ultra");
        let file_exists = file_cand.is_file();
        let lib_exists = lib_cand.is_file();
        if file_exists && lib_exists {
            return Err(ParseError::new(
                line_no,
                format!(
                    "ambiguous module `{raw_path}`: both `{}` and `{}` exist",
                    file_cand.display(),
                    lib_cand.display()
                ),
            ));
        } else if file_exists {
            file_cand
        } else if lib_exists {
            lib_cand
        } else {
            return Ok(None);
        }
    };
    let src = std::fs::read_to_string(&resolved).map_err(|e| {
        ParseError::new(
            line_no,
            format!("read module `{}`: {e}", resolved.display()),
        )
    })?;
    let canon = std::fs::canonicalize(&resolved).unwrap_or_else(|_| resolved.clone());
    let next_base = canon
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| root.to_path_buf());
    let label = file_display_label(&canon);
    Ok(Some(ResolvedTarget {
        origin: ModuleOrigin::File {
            canon,
            base_dir: next_base,
            label,
        },
        src,
    }))
}

fn try_resolve_env_lib_paths(
    search_path: &str,
    line_no: usize,
) -> Result<Option<ResolvedTarget>, ParseError> {
    if let Some(val) = std::env::var_os("ULTRA_LIB_PATH") {
        for root in std::env::split_paths(&val) {
            if root.as_os_str().is_empty() || !root.is_dir() {
                continue;
            }
            if let Some(found) = try_resolve_in_root(&root, search_path, line_no)? {
                return Ok(Some(found));
            }
        }
    }
    Ok(None)
}

fn try_resolve_ancestor_libs(
    start_dirs: &[PathBuf],
    search_path: &str,
    line_no: usize,
) -> Result<Option<ResolvedTarget>, ParseError> {
    let mut checked: HashSet<PathBuf> = HashSet::new();
    for start in start_dirs {
        for anc in start.ancestors() {
            let lib_dir = anc.join("lib");
            if !lib_dir.is_dir() {
                continue;
            }
            let canon_lib = std::fs::canonicalize(&lib_dir).unwrap_or(lib_dir);
            if !checked.insert(canon_lib.clone()) {
                continue;
            }
            if let Some(found) = try_resolve_in_root(&canon_lib, search_path, line_no)? {
                return Ok(Some(found));
            }
        }
    }
    Ok(None)
}

fn resolve_import_target(
    importer: &ModuleOrigin,
    raw_path: &str,
    line_no: usize,
) -> Result<ResolvedTarget, ParseError> {
    // 1. Explicit relative or absolute paths (`./...`, `../...`, `/...`).
    if is_relative_import(raw_path) {
        return match importer {
            ModuleOrigin::Std { vdir, .. } => resolve_std_relative(vdir, raw_path)
                .map(|(key, src)| ResolvedTarget {
                    origin: ModuleOrigin::Std {
                        key,
                        vdir: std_virtual_dir(key),
                    },
                    src: src.to_string(),
                })
                .ok_or_else(|| {
                    ParseError::new(
                        line_no,
                        format!(
                            "unknown library module `{raw_path}` relative to `{vdir}` (available: {})",
                            available_std_modules()
                        ),
                    )
                }),
            ModuleOrigin::File { base_dir, .. } => resolve_fs_target(base_dir, raw_path, line_no),
            ModuleOrigin::Memory { .. } => Err(ParseError::new(
                line_no,
                format!(
                    "cannot resolve relative/local module `{raw_path}` without a source file path (builtin libs: {})",
                    available_std_modules()
                ),
            )),
        };
    }

    // 2. Bare package / library path (`use <pkg>` or `use <pkg>/<subpath>`).
    let canon = canonicalize_std_key(raw_path);
    let search_path = if raw_path.ends_with(".ultra") {
        raw_path
    } else {
        canon.as_str()
    };

    // Embedded builtin module importing another package: resolve via embedded BUILTIN_LIBS first
    // so embedded graphs stay self-consistent without mixing File and Builtin IDs.
    if let ModuleOrigin::Std { .. } = importer {
        if let Some((key, src)) = lookup_std_module(&canon) {
            return Ok(ResolvedTarget {
                origin: ModuleOrigin::Std {
                    key,
                    vdir: std_virtual_dir(key),
                },
                src: src.to_string(),
            });
        }
        return Err(ParseError::new(
            line_no,
            format!(
                "unknown library module `{raw_path}` (available: {})",
                available_std_modules()
            ),
        ));
    }

    // (a) Search `ULTRA_LIB_PATH` (colon/semicolon-separated roots).
    if let Some(found) = try_resolve_env_lib_paths(search_path, line_no)? {
        return Ok(found);
    }

    // In-memory `parse_module` / `parse_module_with_std`: check embedded BUILTIN_LIBS first
    // (keeps `loaded_std` consistent), then fall back to CWD ancestor `lib/` discovery.
    if let ModuleOrigin::Memory { .. } = importer {
        if let Some((key, src)) = lookup_std_module(&canon) {
            return Ok(ResolvedTarget {
                origin: ModuleOrigin::Std {
                    key,
                    vdir: std_virtual_dir(key),
                },
                src: src.to_string(),
            });
        }
        if let Ok(cwd) = std::env::current_dir()
            && let Some(found) = try_resolve_ancestor_libs(&[cwd], search_path, line_no)?
        {
            return Ok(found);
        }
        return Err(ParseError::new(
            line_no,
            format!(
                "unknown library module `{raw_path}` (builtin libs: {})",
                available_std_modules()
            ),
        ));
    }

    // (b) File-based module: walk ancestor directories of importing file & CWD looking for `lib/`.
    if let ModuleOrigin::File { base_dir, .. } = importer {
        let mut starts = vec![base_dir.clone()];
        if let Ok(cwd) = std::env::current_dir() {
            starts.push(cwd);
        }
        if let Some(found) = try_resolve_ancestor_libs(&starts, search_path, line_no)? {
            return Ok(found);
        }
        // Local project subdirectory fallback (`use sub/mod` relative to importing file).
        if let Some(found) = try_resolve_in_root(base_dir, raw_path, line_no)? {
            return Ok(found);
        }
    }

    // (c) Fallback to embedded `BUILTIN_LIBS` so standalone `ultra` works outside the repo.
    if let Some((key, src)) = lookup_std_module(&canon) {
        return Ok(ResolvedTarget {
            origin: ModuleOrigin::Std {
                key,
                vdir: std_virtual_dir(key),
            },
            src: src.to_string(),
        });
    }

    Err(ParseError::new(
        line_no,
        format!(
            "module `{raw_path}` not found in ULTRA_LIB_PATH, ancestor `lib/` directories, or builtin libs ({})",
            available_std_modules()
        ),
    ))
}

fn resolve_fs_target(
    base_dir: &Path,
    raw_path: &str,
    line_no: usize,
) -> Result<ResolvedTarget, ParseError> {
    if let Some(found) = try_resolve_in_root(base_dir, raw_path, line_no)? {
        return Ok(found);
    }
    if raw_path.ends_with(".ultra") {
        let p = base_dir.join(raw_path);
        Err(ParseError::new(
            line_no,
            format!("module `{raw_path}` not found (`{}`)", p.display()),
        ))
    } else {
        let clean = raw_path.trim_end_matches('/');
        let file_cand = base_dir.join(format!("{clean}.ultra"));
        let lib_cand = base_dir.join(clean).join("lib.ultra");
        Err(ParseError::new(
            line_no,
            format!(
                "module `{raw_path}` not found (checked `{}` and `{}`)",
                file_cand.display(),
                lib_cand.display()
            ),
        ))
    }
}

fn file_display_label(path: &Path) -> String {
    if path.file_name().and_then(|n| n.to_str()) == Some("lib.ultra")
        && let Some(parent) = path.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str())
    {
        return format!("{parent}/lib.ultra");
    }
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Rewrites `<alias>.<sym>` references across the module source (skipping string/char
/// literals, comments, and `use`/`export` lines) while validating that `<sym>` is
/// publicly exported by the aliased module.
fn rewrite_module_aliases(
    src: &str,
    aliases: &HashMap<String, (String, HashSet<String>)>,
) -> Result<String, ParseError> {
    if aliases.is_empty() {
        return Ok(src.to_string());
    }
    let mut out = String::with_capacity(src.len());
    for (idx, raw_line) in src.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim_start();
        let first_word = trimmed.split_whitespace().next().unwrap_or("");
        if matches!(first_word, "use" | "export") {
            out.push_str(raw_line);
            out.push('\n');
            continue;
        }
        let bytes = raw_line.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            let b = bytes[i];
            // String literal: copy verbatim
            if b == b'"' {
                let start = i;
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        i += 2;
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                out.push_str(&raw_line[start..i]);
                continue;
            }
            // Char literal: copy verbatim
            if b == b'\'' {
                let start = i;
                i += 1;
                if i < bytes.len() && bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                } else if i < bytes.len() {
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == b'\'' {
                    i += 1;
                }
                out.push_str(&raw_line[start..i]);
                continue;
            }
            // Comment: copy remainder of line verbatim
            if b == b'#' || (b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/') {
                out.push_str(&raw_line[i..]);
                break;
            }
            // Identifier start: check for `<alias>.<sym>`
            if b.is_ascii_alphabetic() || b == b'_' {
                let id1_start = i;
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let id1 = &raw_line[id1_start..i];
                if i < bytes.len()
                    && bytes[i] == b'.'
                    && i + 1 < bytes.len()
                    && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'_')
                {
                    let id2_start = i + 1;
                    let mut j = id2_start + 1;
                    while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_')
                    {
                        j += 1;
                    }
                    if let Some((mod_path, exports)) = aliases.get(id1) {
                        let id2 = &raw_line[id2_start..j];
                        if !exports.contains(id2) {
                            return Err(ParseError::new(
                                line_no,
                                format!(
                                    "module alias `{id1}` (`{mod_path}`) does not export `{id2}`"
                                ),
                            ));
                        }
                        out.push_str(id2);
                        i = j;
                        continue;
                    }
                }
                out.push_str(id1);
                continue;
            }
            out.push(b as char);
            i += 1;
        }
        out.push('\n');
    }
    Ok(out)
}

fn remap_name(name: &mut String, mangle: &HashMap<String, String>) {
    if let Some(mangled) = mangle.get(name.as_str()) {
        *name = mangled.clone();
    }
}

fn mangle_tx_ops(ops: &mut [TxOp], mangle: &HashMap<String, String>) {
    for op in ops {
        match op {
            TxOp::CallFn { func, .. } => remap_name(func, mangle),
            TxOp::ConstGet { name, .. } | TxOp::ConstLen { name } => remap_name(name, mangle),
            _ => {}
        }
    }
}

fn mangle_io_expr(
    expr: &mut IoExpr,
    mangle: &HashMap<String, String>,
    locals: &HashSet<String>,
) {
    match expr {
        IoExpr::IoCall { func, .. }
        | IoExpr::FnCall { func, .. }
        | IoExpr::ThreadSpawn { func, .. } => remap_name(func, mangle),
        IoExpr::StepTx { tx, .. } => remap_name(tx, mangle),
        IoExpr::ConstGet { name, .. } | IoExpr::ConstLen { name } => remap_name(name, mangle),
        IoExpr::MemCountClass { lut, .. }
        | IoExpr::MemCountRuns { lut, .. }
        | IoExpr::MemFindClass { lut, .. } => remap_name(lut, mangle),
        IoExpr::ExtCall { name, args } => {
            if matches!(
                name.as_str(),
                "__struct_alloc"
                    | "__struct_sizeof"
                    | "__struct_offsetof"
                    | "__struct_cast"
                    | "__actor_ref"
                    | "__proto_cast"
                    | "__proto_tag"
                    | "__pmatch_check"
            ) {
                if let Some(IoArg::Str(sname)) = args.first_mut() {
                    remap_name(sname, mangle);
                }
            } else if name == "__proto_send" {
                if let Some(IoArg::Str(pname)) = args.get_mut(2) {
                    remap_name(pname, mangle);
                }
            } else if name == "__proto_call" {
                if let Some(IoArg::Str(pname)) = args.get_mut(3) {
                    remap_name(pname, mangle);
                }
            } else if name == "__struct_get" {
                if let Some(IoArg::Var(v)) = args.first_mut()
                    && !locals.contains(v.as_str())
                {
                    remap_name(v, mangle);
                }
            } else {
                remap_name(name, mangle);
            }
        }
        IoExpr::Val(IoArg::Var(v)) if !locals.contains(v.as_str()) => {
            remap_name(v, mangle);
        }
        _ => {}
    }
}

fn mangle_io_stmts(
    stmts: &mut [IoStmt],
    mangle: &HashMap<String, String>,
    locals: &mut HashSet<String>,
) {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { name, expr } => {
                mangle_io_expr(expr, mangle, locals);
                locals.insert(name.clone());
            }
            IoStmt::Set { expr, .. }
            | IoStmt::Expr(expr)
            | IoStmt::Return { expr: Some(expr) } => {
                mangle_io_expr(expr, mangle, locals);
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                let mut b_locals = locals.clone();
                mangle_io_stmts(body, mangle, &mut b_locals);
                let mut e_locals = locals.clone();
                mangle_io_stmts(else_body, mangle, &mut e_locals);
            }
            IoStmt::While { body, .. } => {
                let mut b_locals = locals.clone();
                mangle_io_stmts(body, mangle, &mut b_locals);
            }
            IoStmt::ForRange { var, body, .. } => {
                let mut b_locals = locals.clone();
                b_locals.insert(var.clone());
                mangle_io_stmts(body, mangle, &mut b_locals);
            }
            IoStmt::ForTbl { id_var, body, .. } => {
                let mut b_locals = locals.clone();
                b_locals.insert(id_var.clone());
                mangle_io_stmts(body, mangle, &mut b_locals);
            }
            _ => {}
        }
    }
}

fn mangle_module_symbols(module: &mut Module, mangle: &HashMap<String, String>) {
    if mangle.is_empty() {
        return;
    }
    for c in &mut module.consts {
        remap_name(&mut c.name, mangle);
    }
    for s in &mut module.structs {
        remap_name(&mut s.name, mangle);
    }
    for p in &mut module.protocols {
        remap_name(&mut p.name, mangle);
        for v in &mut p.variants {
            for f in &mut v.fields {
                if let ProtoTy::ActorRef(target) = &mut f.ty {
                    remap_name(target, mangle);
                }
            }
            if let Some(ProtoTy::ActorRef(target)) = &mut v.ret_ty {
                remap_name(target, mangle);
            }
        }
        p.schema_hash = ProtocolDef::compute_schema_hash(&p.name, &p.variants);
    }
    for e in &mut module.externs {
        remap_name(&mut e.alias, mangle);
    }
    for f in &mut module.fns {
        remap_name(&mut f.name, mangle);
        for op in &mut f.ops {
            match op {
                Op::Map { func, .. }
                | Op::Zip { func, .. }
                | Op::Fold { func, .. }
                | Op::Scan { func, .. }
                | Op::Gen { func, .. }
                | Op::Gen2 { func, .. }
                | Op::Fix { func, .. }
                | Op::Call { func, .. } => remap_name(func, mangle),
                Op::ConstGet { name, .. } | Op::ConstLen { name } => remap_name(name, mangle),
                _ => {}
            }
        }
    }
    for tx in &mut module.txs {
        remap_name(&mut tx.name, mangle);
        mangle_tx_ops(&mut tx.ops, mangle);
    }
    for inv in &mut module.invs {
        if let InvKind::Expr { ops } = &mut inv.kind {
            mangle_tx_ops(ops, mangle);
        }
    }
    for io in module.ios.iter_mut().chain(module.tests.iter_mut()) {
        for sname in io.param_structs.iter_mut().flatten() {
            if let Some(proto_name) = crate::parse_actor_ref_type(sname) {
                let mut inner = proto_name.to_string();
                remap_name(&mut inner, mangle);
                *sname = format!("ActorRef<{inner}>");
            } else {
                remap_name(sname, mangle);
            }
        }
        let mut locals: HashSet<String> = io.params.iter().cloned().collect();
        mangle_io_stmts(&mut io.body, mangle, &mut locals);
    }
    // Rename `io` declarations after rewriting bodies (test names are never mangled).
    for io in &mut module.ios {
        remap_name(&mut io.name, mangle);
    }
}

fn collect_local_defined_syms(module: &Module) -> HashSet<String> {
    let mut syms = HashSet::new();
    for c in &module.consts {
        if !c.name.starts_with("__lut_") {
            syms.insert(c.name.clone());
        }
    }
    for s in &module.structs {
        syms.insert(s.name.clone());
    }
    for p in &module.protocols {
        syms.insert(p.name.clone());
    }
    for e in &module.externs {
        syms.insert(e.alias.clone());
    }
    for f in &module.fns {
        syms.insert(f.name.clone());
    }
    for tx in &module.txs {
        syms.insert(tx.name.clone());
    }
    for io in &module.ios {
        syms.insert(io.name.clone());
        if let Some(fname) = io.name.strip_prefix("__finit_") {
            syms.insert(fname.to_string());
        }
    }
    syms
}

fn parse_fiber_lower_error(msg: String) -> ParseError {
    if let Some(rest) = msg.strip_prefix("line ")
        && let Some((num_str, tail)) = rest.split_once(": ")
        && let Ok(line) = num_str.parse::<usize>()
    {
        return ParseError::new(line, tail.to_string());
    }
    ParseError::new(1, msg)
}

/// Parses an ultralang flat text module into a validated AST.
pub fn parse_module(src: &str) -> Result<Module, ParseError> {
    let mut graph = ModuleGraph::new();
    let hash = blake3::hash(src.as_bytes());
    let origin = ModuleOrigin::Memory {
        id: format!("mem:{}", hash.to_hex()),
        label: "<module>".to_string(),
    };
    let (module, _) = parse_module_in_graph(src, origin, &mut graph, true)?;
    Ok(module)
}

/// Parses an ultralang source string associated with a filesystem `path` so relative
/// (`use ./foo`, `use ../bar`) and local (`use libs/codec`) imports resolve against
/// `path.parent()` with diamond deduplication and cycle detection.
pub fn parse_module_from_path(src: &str, path: &Path) -> Result<Module, ParseError> {
    let mut graph = ModuleGraph::new();
    parse_module_from_path_in_graph(src, path, &mut graph)
}

/// Parses an ultralang source string at `path` sharing an existing `ModuleGraph`
/// (used across files in a multi-file project directory).
pub fn parse_module_from_path_in_graph(
    src: &str,
    path: &Path,
    graph: &mut ModuleGraph,
) -> Result<Module, ParseError> {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let base_dir = canon
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let label = file_display_label(&canon);
    let origin = ModuleOrigin::File {
        canon,
        base_dir,
        label,
    };
    let (module, _) = parse_module_in_graph(src, origin, graph, true)?;
    Ok(module)
}

/// Parses an ultralang flat text module while sharing the set of already-imported
/// `use std/<mod>` modules across files in a multi-file directory.
fn is_assign_op(tok: &str) -> bool {
    matches!(
        tok,
        "=" | "+=" | "-=" | "*=" | "|=" | "&=" | "^=" | "<<=" | ">>="
    )
}

pub fn parse_module_with_std(
    src: &str,
    loaded_std: &mut HashSet<String>,
) -> Result<Module, ParseError> {
    let mut graph = ModuleGraph::new();
    for k in loaded_std.iter() {
        let canon_k = canonicalize_std_key(k);
        let id = format!("std:{canon_k}");
        // Populate export set for pre-loaded std modules so `use ... as alias` still works.
        if let Some((std_key, std_src)) = lookup_std_module(&canon_k) {
            let mut probe = ModuleGraph::new();
            let probe_origin = ModuleOrigin::Std {
                key: std_key,
                vdir: std_virtual_dir(std_key),
            };
            let exports = parse_module_in_graph(std_src, probe_origin, &mut probe, false)
                .map(|(_, e)| e)
                .unwrap_or_default();
            graph.loaded.insert(id, exports);
        } else {
            graph.loaded.insert(id, HashSet::new());
        }
    }
    let hash = blake3::hash(src.as_bytes());
    let origin = ModuleOrigin::Memory {
        id: format!("mem:{}", hash.to_hex()),
        label: "<module>".to_string(),
    };
    let (module, _) = parse_module_in_graph(src, origin, &mut graph, true)?;
    for id in graph.loaded.keys() {
        if let Some(std_k) = id.strip_prefix("std:") {
            loaded_std.insert(std_k.to_string());
        }
    }
    Ok(module)
}

fn parse_module_in_graph(
    src: &str,
    origin: ModuleOrigin,
    graph: &mut ModuleGraph,
    is_root: bool,
) -> Result<(Module, HashSet<String>), ParseError> {
    let mod_id = origin.canonical_id();
    let mod_label = origin.display_label();

    // 1. 1-pass scan for top-level `use` edges and optional `export` whitelist.
    let headers = scan_module_headers(src)?;

    // Push current module onto active DFS stack for cycle detection.
    graph.visiting.push((mod_id.clone(), mod_label.clone()));

    let mut deps_merged = Module::default();
    let mut all_imported_exports: HashSet<String> = HashSet::new();
    let mut aliases: HashMap<String, (String, HashSet<String>)> = HashMap::new();

    for u in &headers.uses {
        let target = match resolve_import_target(&origin, &u.raw_path, u.line) {
            Ok(t) => t,
            Err(e) => {
                graph.visiting.pop();
                return Err(e);
            }
        };
        let target_id = target.origin.canonical_id();
        let target_label = target.origin.display_label();

        // Cycle detection: check if target is currently on the active DFS stack.
        if let Some(pos) = graph.visiting.iter().position(|(id, _)| id == &target_id) {
            let mut chain: Vec<String> = graph.visiting[pos..]
                .iter()
                .map(|(_, lbl)| lbl.clone())
                .collect();
            chain.push(target_label);
            graph.visiting.pop();
            return Err(ParseError::new(
                u.line,
                format!("import cycle detected: {}", chain.join(" -> ")),
            ));
        }

        // Diamond deduplication: reuse exports if already loaded, else parse once.
        let dep_exports = if let Some(cached_exports) = graph.loaded.get(&target_id) {
            cached_exports.clone()
        } else {
            let (mut dep_mod, exports) =
                match parse_module_in_graph(&target.src, target.origin, graph, false) {
                    Ok(res) => res,
                    Err(e) => {
                        graph.visiting.pop();
                        return Err(ParseError::new(
                            u.line,
                            format!("in module `{}`: {e}", u.raw_path),
                        ));
                    }
                };
            dep_mod.tests.clear();
            if let Some(st) = &mut dep_mod.state {
                st.from_import = true;
            }
            if let Err(e) = deps_merged.merge(dep_mod) {
                graph.visiting.pop();
                return Err(ParseError::new(u.line, e));
            }
            exports
        };

        all_imported_exports.extend(dep_exports.iter().cloned());
        if let Some(alias) = &u.alias {
            aliases.insert(alias.clone(), (u.raw_path.clone(), dep_exports));
        }
    }

    // 2. Rewrite `<alias>.<sym>` references against validated exported sets.
    let rewritten_src = match rewrite_module_aliases(src, &aliases) {
        Ok(s) => s,
        Err(e) => {
            graph.visiting.pop();
            return Err(e);
        }
    };

    // 2.5. Lower stackless `fiber` declarations and `fiber_new`/`fiber_step`/`fiber_result`
    //      intrinsics cleanly after `use` expansion so imported and local fibers share one
    //      consistent dispatch & arity table before parsing into standard UltraIR.
    let imported_fibers: HashMap<String, usize> = deps_merged
        .ios
        .iter()
        .filter_map(|io| {
            io.name
                .strip_prefix("__finit_")
                .map(|fname| (fname.to_string(), io.params.len()))
        })
        .collect();
    let lowered_src = match crate::fiber_lower::lower_fibers_source_with_imported(
        &rewritten_src,
        &imported_fibers,
    ) {
        Ok((s, _)) => s,
        Err(e) => {
            graph.visiting.pop();
            return Err(parse_fiber_lower_error(e));
        }
    };

    // 3. Parse this module's own body (skipping `use`/`export` already processed above).
    let mut local_mod = match parse_single_module_body(&lowered_src, deps_merged.state.as_ref()) {
        Ok(m) => m,
        Err(e) => {
            graph.visiting.pop();
            return Err(e);
        }
    };

    // 4. Compute visibility, validate explicit `export` whitelist, and mangle private symbols.
    let defined_local = collect_local_defined_syms(&local_mod);
    let (private_syms, exported_syms) = if let Some(export_list) = &headers.exports {
        let mut exp_set = HashSet::new();
        for (line_no, sym) in export_list {
            if !defined_local.contains(sym) && !all_imported_exports.contains(sym) {
                graph.visiting.pop();
                return Err(ParseError::new(
                    *line_no,
                    format!("cannot export `{sym}`: not defined or imported in this module"),
                ));
            }
            exp_set.insert(sym.clone());
        }
        let mut privs = HashSet::new();
        for sym in &defined_local {
            if sym == "__fiber_dispatch" {
                continue;
            }
            if let Some(fname) = sym
                .strip_prefix("__finit_")
                .or_else(|| sym.strip_prefix("__fstep_"))
            {
                if !exp_set.contains(fname) {
                    privs.insert(sym.clone());
                }
                continue;
            }
            if !exp_set.contains(sym) && !(is_root && sym == "main") {
                privs.insert(sym.clone());
            }
        }
        (privs, exp_set)
    } else {
        let mut privs = HashSet::new();
        let mut exp_set = all_imported_exports;
        for sym in &defined_local {
            if sym == "__fiber_dispatch" {
                continue;
            }
            if let Some(fname) = sym
                .strip_prefix("__finit_")
                .or_else(|| sym.strip_prefix("__fstep_"))
            {
                if is_file_private_name(fname) {
                    privs.insert(sym.clone());
                } else {
                    exp_set.insert(sym.clone());
                }
                continue;
            }
            if is_file_private_name(sym) {
                privs.insert(sym.clone());
            } else {
                exp_set.insert(sym.clone());
            }
        }
        (privs, exp_set)
    };

    if !private_syms.is_empty() {
        let prefix = module_mangle_prefix(&mod_id);
        let mangle_map: HashMap<String, String> = private_syms
            .into_iter()
            .map(|sym| (sym.clone(), format!("{prefix}{sym}")))
            .collect();
        mangle_module_symbols(&mut local_mod, &mangle_map);
    }

    // 5. Merge dependencies + local module in topological order.
    if !is_root {
        local_mod.tests.clear();
    }
    if let Err(e) = deps_merged.merge(local_mod) {
        graph.visiting.pop();
        return Err(ParseError::new(1, e));
    }

    graph.visiting.pop();
    graph.loaded.insert(mod_id, exported_syms.clone());
    Ok((deps_merged, exported_syms))
}

fn parse_single_module_body(
    src: &str,
    imported_state: Option<&StateSchema>,
) -> Result<Module, ParseError> {
    let mut module = Module::default();
    let mut section = Section::None;
    let mut current_extern_lib = String::new();

    for (idx, raw_line) in src.lines().enumerate() {
        let line_no = idx + 1;
        // Inside an `io` or `test` section, preserve raw lines (with quotes intact) until top-level header or depth-0 `end`.
        if let Section::Io(_, ref mut io_lines, ref mut depth, _) = section {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
                continue;
            }
            let mut ws = trimmed.split_whitespace();
            let first = ws.next().unwrap_or("");
            let is_assign = ws.next().is_some_and(is_assign_op);
            if *depth == 0
                && !is_assign
                && matches!(
                    first,
                    "end"
                        | "state"
                        | "const"
                        | "lut"
                        | "struct"
                        | "protocol"
                        | "fn"
                        | "tx"
                        | "inv"
                        | "io"
                        | "test"
                        | "extern"
                        | "ext"
                        | "use"
                        | "export"
                )
            {
                flush_section(&mut module, &mut section, imported_state, line_no)?;
                if first == "end" {
                    continue;
                }
            } else {
                let code_part = strip_comment(trimmed).trim();
                for sub in split_semicolon_top(code_part) {
                    let s = sub.trim();
                    if s.is_empty() {
                        continue;
                    }
                    let mut sws = s.split_whitespace();
                    let sf = sws.next().unwrap_or("");
                    let s_assign = sws.next().is_some_and(is_assign_op);
                    let is_inline_if = sf == "if"
                        && s.split_whitespace().last() == Some("end")
                        && s.split_whitespace().any(|t| t == "then");
                    if !s_assign
                        && !is_inline_if
                        && matches!(
                            sf,
                            "while"
                                | "if"
                                | "for"
                                | "for_range"
                                | "for_tbl"
                                | "for_lines"
                                | "for_split"
                                | "for_runs"
                                | "match"
                                | "pmatch"
                        )
                    {
                        *depth += 1;
                    } else if !s_assign && sf == "end" {
                        *depth = depth.saturating_sub(1);
                    }
                }
                io_lines.push((line_no, raw_line.to_string()));
                continue;
            }
        }

        let line = strip_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line == "end" {
            flush_section(&mut module, &mut section, imported_state, line_no)?;
            continue;
        }

        let mut ws = line.split_whitespace();
        let first = ws.next().unwrap_or("");
        let is_assign = ws.next().is_some_and(is_assign_op);
        match if is_assign { "" } else { first } {
            "use" | "export" => {
                flush_section(&mut module, &mut section, imported_state, line_no)?;
                // Already processed during the 1-pass module graph header phase.
            }
            "const" => {
                flush_section(&mut module, &mut section, imported_state, line_no)?;
                parse_const_start(line, line_no, &mut module, &mut section)?;
            }
            "lut" => {
                flush_section(&mut module, &mut section, imported_state, line_no)?;
                parse_lut_decl(line, line_no, &mut module)?;
            }
            "struct" => {
                flush_section(&mut module, &mut section, imported_state, line_no)?;
                parse_struct_start(line, line_no, &mut module, &mut section)?;
            }
            "protocol" => {
                flush_section(&mut module, &mut section, imported_state, line_no)?;
                parse_protocol_start(line, line_no, &mut section)?;
            }
            "extern" => {
                flush_section(&mut module, &mut section, imported_state, line_no)?;
                current_extern_lib = io_parser::parse_extern_lib(raw_line.trim(), line_no)?;
            }
            "ext" => {
                flush_section(&mut module, &mut section, imported_state, line_no)?;
                let ext = io_parser::parse_ext_decl(line, &current_extern_lib, line_no)?;
                module.externs.push(ext);
            }
            "io" => {
                flush_section(&mut module, &mut section, imported_state, line_no)?;
                let io = io_parser::parse_io_header(line, line_no)?;
                section = Section::Io(io, Vec::new(), 0, false);
            }
            "test" => {
                flush_section(&mut module, &mut section, imported_state, line_no)?;
                let test_def = io_parser::parse_test_header(line, line_no)?;
                if module.tests.iter().any(|t| t.name == test_def.name) {
                    return Err(ParseError::new(
                        line_no,
                        format!("duplicate test `{}`", test_def.name),
                    ));
                }
                section = Section::Io(test_def, Vec::new(), 0, true);
            }
            "state" => {
                flush_section(&mut module, &mut section, imported_state, line_no)?;
                if module.state.is_some() {
                    return Err(ParseError::new(
                        line_no,
                        "only one `state` block is allowed per module",
                    ));
                }
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() != 2 {
                    return Err(ParseError::new(line_no, "expected: state <Name>"));
                }
                let name = parts[1].to_string();
                section = Section::State(StateSchema {
                    id: NominalId::from_label("state", &name),
                    name,
                    regs: Vec::new(),
                    tables: Vec::new(),
                    rels: Vec::new(),
                    queues: Vec::new(),
                    from_import: false,
                });
            }
            "fn" => {
                flush_section(&mut module, &mut section, imported_state, line_no)?;
                let (f, env) = parse_fn_header(line, line_no)?;
                section = Section::Fn(f, env);
            }
            "tx" => {
                flush_section(&mut module, &mut section, imported_state, line_no)?;
                let (tx, env) = parse_tx_header(line, line_no)?;
                section = Section::Tx(tx, env);
            }
            "inv" => {
                flush_section(&mut module, &mut section, imported_state, line_no)?;
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() == 2 {
                    section = Section::Inv(parts[1].to_string());
                } else if parts.len() > 2 {
                    // Single-line form: `inv <name> <kind ...>` OR anonymous `inv <kind ...>`
                    let eff_state = module.state.as_ref().or(imported_state);
                    let reg_names = state_reg_names_opt(eff_state);
                    let (inv_name, pred_parts) = if is_inv_predicate_kw(parts[1])
                        && !parts.get(2).is_some_and(|t| is_inv_predicate_kw(t))
                    {
                        (format!("inv_{}", module.invs.len()), &parts[1..])
                    } else {
                        (parts[1].to_string(), &parts[2..])
                    };
                    let kind = parse_inv_kind(pred_parts, &reg_names, eff_state, line_no)?;
                    module.invs.push(InvDef {
                        name: inv_name,
                        kind,
                    });
                } else {
                    return Err(ParseError::new(
                        line_no,
                        format!("expected invariant definition; {VALID_INV_FORMS}"),
                    ));
                }
            }
            _ => match &mut section {
                Section::None => {
                    return Err(ParseError::new(
                        line_no,
                        format!("unexpected line outside block: `{line}`"),
                    ));
                }
                Section::State(schema) => parse_state_item(schema, line, line_no)?,
                Section::Fn(f, env) => {
                    for sub in expand_parens_lines(line, line_no)? {
                        let slot = ValRef((f.params.len() + f.ops.len()) as u16);
                        let (binding, op) = parse_fn_op(&sub, env, line_no)?;
                        f.ops.push(op);
                        if let Some(name) = binding {
                            env.insert(name, slot);
                        }
                    }
                }
                Section::Tx(tx, env) => {
                    let eff_state = module.state.as_ref().or(imported_state);
                    let reg_names = state_reg_names_opt(eff_state);
                    let param_names: std::collections::HashSet<&str> =
                        tx.params.iter().map(|p| p.name.as_str()).collect();
                    let param_count = tx.params.len();
                    for raw_stmt in split_semicolon_top(line) {
                        let stmt = raw_stmt.trim();
                        if stmt.is_empty() {
                            continue;
                        }
                        let stmt = strip_tx_return(stmt, env, &reg_names, line_no)?;
                        let rewritten = desugar_tx_reg_stmt(stmt, &reg_names, &param_names);
                        for sub in expand_parens_lines(&rewritten, line_no)? {
                            let (binding, op) = parse_tx_op(
                                &sub,
                                env,
                                &reg_names,
                                eff_state,
                                &mut tx.ops,
                                param_count,
                                line_no,
                            )?;
                            let slot = ValRef((param_count + tx.ops.len()) as u16);
                            tx.ops.push(op);
                            if let Some(name) = binding {
                                env.insert(name, slot);
                            }
                        }
                    }
                }
                Section::Inv(name) => {
                    let parts: Vec<&str> = line.split_whitespace().collect();
                    let eff_state = module.state.as_ref().or(imported_state);
                    let reg_names = state_reg_names_opt(eff_state);
                    let kind = parse_inv_kind(&parts, &reg_names, eff_state, line_no)?;
                    let inv_name = std::mem::take(name);
                    module.invs.push(InvDef {
                        name: inv_name,
                        kind,
                    });
                    section = Section::None;
                }
                Section::Const(name, vals) => {
                    let closed = parse_const_items(line, vals, line_no)?;
                    if closed {
                        if vals.is_empty() {
                            return Err(ParseError::new(
                                line_no,
                                format!("const `{name}` must contain at least one value"),
                            ));
                        }
                        let cname = std::mem::take(name);
                        let cvals = std::mem::take(vals);
                        module.consts.push(crate::ConstDef {
                            name: cname,
                            values: cvals,
                        });
                        section = Section::None;
                    }
                }
                Section::Struct(_, fields) => {
                    for part in line.split(',') {
                        let p = part.trim();
                        if !p.is_empty() {
                            fields.push(parse_struct_field_spec(p, line_no)?);
                        }
                    }
                }
                Section::Protocol(_, variants) => {
                    parse_protocol_variant_line(line, line_no, variants)?;
                }
                Section::Io(_, _, _, _) => unreachable!("handled above"),
            },
        }
    }

    let last_line = src.lines().count().max(1);
    flush_section(&mut module, &mut section, imported_state, last_line)?;
    resolve_deferred_table_cols(&mut module, last_line)?;
    Ok(module)
}

/// Expands inline parenthesized sub-expressions `(op a b ...)` inside `fn`/`tx` lines into
/// flat SSA temp bindings (`__p_<line>_<n> = op a b ...`) followed by the flattened outer line.
/// Respects char literals `'('` and `')'`. Fast-paths lines with no parentheses.
fn expand_parens_lines(line: &str, line_no: usize) -> Result<Vec<String>, ParseError> {
    if !line.contains('(') && !line.contains(')') {
        let mut expanded = Vec::with_capacity(1);
        let mut in_idx = 0usize;
        expand_infix_line(line, line_no, &mut in_idx, &mut expanded);
        return Ok(expanded);
    }
    let mut out = Vec::new();
    let mut cur = line.to_string();
    let mut tmp_idx = 0usize;
    loop {
        // Find the innermost `(...)` outside char literals.
        let bytes = cur.as_bytes();
        let mut last_open: Option<usize> = None;
        let mut match_pair: Option<(usize, usize)> = None;
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'\'' {
                i += 1;
                if i < bytes.len() && bytes[i] == b'\\' {
                    i += 2;
                } else {
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == b'\'' {
                    i += 1;
                }
                continue;
            }
            if bytes[i] == b'(' {
                last_open = Some(i);
            } else if bytes[i] == b')' {
                if let Some(open) = last_open {
                    match_pair = Some((open, i));
                    break;
                }
                return Err(ParseError::new(line_no, "unexpected `)` without matching `(`"));
            }
            i += 1;
        }
        let Some((open, close)) = match_pair else {
            if last_open.is_some() {
                return Err(ParseError::new(line_no, "unclosed `(` in expression"));
            }
            break;
        };
        let inner = cur[open + 1..close].trim();
        if inner.is_empty() {
            return Err(ParseError::new(line_no, "empty `()` sub-expression"));
        }
        if cur[..open].trim().is_empty() && cur[close + 1..].trim().is_empty() {
            cur = inner.to_string();
            break;
        }
        let tmp = format!("__p_{line_no}_{tmp_idx}");
        tmp_idx += 1;
        out.push(format!("{tmp} = {inner}"));
        let mut next = String::with_capacity(cur.len());
        next.push_str(&cur[..open]);
        if !next.ends_with(char::is_whitespace) && !next.is_empty() && !next.ends_with('(') {
            next.push(' ');
        }
        next.push_str(&tmp);
        let tail = &cur[close + 1..];
        if !tail.starts_with(char::is_whitespace) && !tail.is_empty() && !tail.starts_with(')') {
            next.push(' ');
        }
        next.push_str(tail);
        cur = next;
    }
    out.push(cur);
    let mut expanded = Vec::with_capacity(out.len());
    let mut in_idx = 0usize;
    for l in out {
        expand_infix_line(&l, line_no, &mut in_idx, &mut expanded);
    }
    Ok(expanded)
}

fn fn_tx_infix_op(tok: &str) -> Option<(u8, &'static str)> {
    Some(match tok {
        "||" => (1, "or"),
        "&&" => (2, "and"),
        "|" => (3, "or"),
        "^" => (4, "xor"),
        "&" => (5, "and"),
        "==" => (6, "eq"),
        "!=" => (6, "ne"),
        "<" => (6, "lt"),
        "<=" => (6, "le"),
        ">" => (6, "gt"),
        ">=" => (6, "ge"),
        "<<" => (7, "shl"),
        ">>" => (7, "shr"),
        "+" => (8, "add"),
        "-" => (8, "sub"),
        "*" => (9, "mul"),
        "/" => (9, "div"),
        "%" => (9, "mod"),
        _ => return None,
    })
}

/// Splits attached leading `!` (e.g. `!has` -> `["!", "has"]`) and unary `-var`
/// (e.g. `-x` -> `["-", "x"]`, preserving negative integer literals like `-5`).
fn split_unary_prefix<'a>(toks: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::with_capacity(toks.len());
    for &t in toks {
        if let Some(rest) = t.strip_prefix('!')
            && !rest.is_empty()
            && !rest.starts_with('=')
        {
            out.push("!");
            out.push(rest);
        } else if let Some(rest) = t.strip_prefix('-')
            && !rest.is_empty()
            && !rest.as_bytes()[0].is_ascii_digit()
        {
            out.push("-");
            out.push(rest);
        } else {
            out.push(t);
        }
    }
    out
}

fn expand_infix_tokens(
    toks: &[&str],
    line_no: usize,
    in_idx: &mut usize,
    out: &mut Vec<String>,
) -> String {
    if toks.len() == 2 && toks[0] == "!" {
        return format!("not {}", toks[1]);
    }
    if toks.len() == 2 && toks[0] == "-" {
        return format!("neg {}", toks[1]);
    }
    if toks.len() < 3 {
        return toks.join(" ");
    }
    let mut split: Option<(usize, u8, &'static str)> = None;
    for (idx, &tok) in toks.iter().enumerate().take(toks.len() - 1).skip(1) {
        if let Some((prec, op_name)) = fn_tx_infix_op(tok)
            && split.is_none_or(|(_, best_prec, _)| prec <= best_prec)
        {
            split = Some((idx, prec, op_name));
        }
    }
    let Some((idx, _, op_name)) = split else {
        if toks.len() >= 2 && matches!(toks[0], "!" | "not" | "-") {
            let un_op = if toks[0] == "-" { "neg" } else { "not" };
            let sub = expand_infix_tokens(&toks[1..], line_no, in_idx, out);
            let arg = if sub.contains(' ') {
                let tmp = format!("__fi_{line_no}_{}", *in_idx);
                *in_idx += 1;
                out.push(format!("{tmp} = {sub}"));
                tmp
            } else {
                sub
            };
            return format!("{un_op} {arg}");
        }
        return toks.join(" ");
    };
    let lhs_str = expand_infix_tokens(&toks[..idx], line_no, in_idx, out);
    let lhs_arg = if lhs_str.contains(' ') {
        let tmp = format!("__fi_{line_no}_{}", *in_idx);
        *in_idx += 1;
        out.push(format!("{tmp} = {lhs_str}"));
        tmp
    } else {
        lhs_str
    };
    let rhs_str = expand_infix_tokens(&toks[idx + 1..], line_no, in_idx, out);
    let rhs_arg = if rhs_str.contains(' ') {
        let tmp = format!("__fi_{line_no}_{}", *in_idx);
        *in_idx += 1;
        out.push(format!("{tmp} = {rhs_str}"));
        tmp
    } else {
        rhs_str
    };
    format!("{op_name} {lhs_arg} {rhs_arg}")
}

fn expand_infix_line(line: &str, line_no: usize, in_idx: &mut usize, out: &mut Vec<String>) {
    let raw_toks: Vec<&str> = line.split_whitespace().collect();
    if raw_toks.is_empty() {
        out.push(line.to_string());
        return;
    }
    let toks = split_unary_prefix(&raw_toks);
    if toks.len() < 2 {
        out.push(line.to_string());
        return;
    }
    if toks.len() >= 3 && toks[1] == "=" {
        let rhs = &toks[2..];
        let has_op = (rhs.len() >= 2 && matches!(rhs[0], "!" | "not" | "-"))
            || rhs
                .iter()
                .skip(1)
                .take(rhs.len().saturating_sub(2))
                .any(|t| fn_tx_infix_op(t).is_some());
        if has_op {
            let lowered = expand_infix_tokens(rhs, line_no, in_idx, out);
            out.push(format!("{} = {lowered}", toks[0]));
            return;
        }
    } else if toks[0] == "guard" && toks.len() >= 3 {
        // Any multi-token expression after `guard` (`guard !has`, `guard not has`,
        // `guard !tbl_has clients cid`, `guard reg_get a >= amt`, `guard a && b`)
        // lowers cleanly into a temp binding + `guard tmp`.
        let rhs = &toks[1..];
        let lowered = expand_infix_tokens(rhs, line_no, in_idx, out);
        let tmp = format!("__fi_{line_no}_{}", *in_idx);
        *in_idx += 1;
        out.push(format!("{tmp} = {lowered}"));
        out.push(format!("guard {tmp}"));
        return;
    } else {
        let has_op = (toks.len() >= 2 && matches!(toks[0], "!" | "not" | "-"))
            || toks
                .iter()
                .skip(1)
                .take(toks.len().saturating_sub(2))
                .any(|t| fn_tx_infix_op(t).is_some());
        if has_op {
            let lowered = expand_infix_tokens(&toks, line_no, in_idx, out);
            out.push(lowered);
            return;
        }
    }
    out.push(line.to_string());
}

fn flush_section(
    module: &mut Module,
    section: &mut Section,
    imported_state: Option<&StateSchema>,
    line_no: usize,
) -> Result<(), ParseError> {
    match std::mem::replace(section, Section::None) {
        Section::None => Ok(()),
        Section::State(s) => {
            module.state = Some(s);
            Ok(())
        }
        Section::Struct(name, fields) => {
            if fields.is_empty() {
                return Err(ParseError::new(
                    line_no,
                    format!("struct `{name}` must declare at least one field"),
                ));
            }
            module.structs.push(build_struct_def(name, fields, line_no)?);
            Ok(())
        }
        Section::Protocol(name, variants) => {
            if variants.is_empty() {
                return Err(ParseError::new(
                    line_no,
                    format!("protocol `{name}` must declare at least one message variant"),
                ));
            }
            if module.protocols.iter().any(|p| p.name == name) {
                return Err(ParseError::new(
                    line_no,
                    format!("duplicate `protocol` definition `{name}`"),
                ));
            }
            module.protocols.push(ProtocolDef::new(name, variants));
            Ok(())
        }
        Section::Fn(f, _) => {
            if f.ops.is_empty() {
                return Err(ParseError::new(
                    line_no,
                    format!("fn `{}` has empty body", f.name),
                ));
            }
            module.fns.push(f);
            Ok(())
        }
        Section::Tx(tx, _) => {
            module.txs.push(tx);
            Ok(())
        }
        Section::Inv(name) => Err(ParseError::new(
            line_no,
            format!("inv `{name}` is missing a predicate; {VALID_INV_FORMS}"),
        )),
        Section::Const(name, _) => Err(ParseError::new(
            line_no,
            format!("const `{name}` is missing closing `]`"),
        )),
        Section::Io(mut io, io_lines, _, is_test) => {
            io.body = io_parser::parse_io_block_with_ctx(
                &io_lines,
                module.state.as_ref().or(imported_state),
                &mut module.consts,
            )?;
            if is_test {
                if !matches!(io.body.last(), Some(crate::IoStmt::Return { .. })) {
                    io.body.push(crate::IoStmt::Return {
                        expr: Some(crate::IoExpr::Val(crate::IoArg::Lit(0))),
                    });
                }
                module.tests.push(io);
            } else {
                module.ios.push(io);
            }
            Ok(())
        }
    }
}

fn split_semicolon_top(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = s.as_bytes();
    let mut start = 0usize;
    let mut in_dq = false;
    let mut in_sq = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if (in_dq || in_sq) && b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if !in_sq && b == b'"' {
            in_dq = !in_dq;
        } else if !in_dq && b == b'\'' {
            in_sq = !in_sq;
        } else if !in_dq && !in_sq && b == b';' {
            parts.push(&s[start..i]);
            start = i + 1;
        }
        i += 1;
    }
    parts.push(&s[start..]);
    parts
}

fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_dq = false;
    let mut in_sq = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_dq {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_dq = false;
            }
        } else if in_sq {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == b'\'' {
                in_sq = false;
            }
        } else {
            if b == b'"' {
                in_dq = true;
            } else if b == b'\'' {
                in_sq = true;
            } else if b == b'#' || (b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/') {
                return &line[..i];
            }
        }
        i += 1;
    }
    line
}

fn parse_fn_header(
    line: &str,
    line_no: usize,
) -> Result<(FnDef, HashMap<String, ValRef>), ParseError> {
    // Format: `fn <name> (<param>:<ty>, ...) -> <ty>` or `fn <name> (<ty>, ...) -> <ty>`
    let rest = line
        .strip_prefix("fn")
        .ok_or_else(|| ParseError::new(line_no, "expected `fn`"))?
        .trim();
    let (before_arrow, ret_str) = rest
        .split_once("->")
        .ok_or_else(|| ParseError::new(line_no, "fn header missing `-> <ret_ty>`"))?;
    let (name_part, params_part) = before_arrow
        .split_once('(')
        .ok_or_else(|| ParseError::new(line_no, "fn header missing `(<params>)`"))?;
    let name = name_part.trim();
    if name.is_empty() {
        return Err(ParseError::new(line_no, "fn header missing function name"));
    }
    let params_inner = params_part
        .trim()
        .strip_suffix(')')
        .ok_or_else(|| ParseError::new(line_no, "fn params missing closing `)`"))?
        .trim();
    let mut params = Vec::new();
    let mut env = HashMap::new();
    if !params_inner.is_empty() {
        for (i, raw) in split_top_level_commas(params_inner).into_iter().enumerate() {
            let trimmed = raw.trim();
            let ty_str = if let Some((lhs, rhs)) = trimmed.split_once(':') {
                let pname = lhs.trim();
                if !pname.is_empty() {
                    env.insert(pname.to_string(), ValRef(i as u16));
                }
                rhs.trim()
            } else {
                trimmed
            };
            params.push(parse_ty(ty_str, line_no)?);
        }
    }
    let ret = parse_ty(ret_str.trim(), line_no)?;
    Ok((
        FnDef {
            name: name.to_string(),
            params,
            ret,
            ops: Vec::new(),
        },
        env,
    ))
}

fn parse_tx_header(
    line: &str,
    line_no: usize,
) -> Result<(TxDef, HashMap<String, ValRef>), ParseError> {
    // Format: `tx <name> (p0:0..7, p1:0..3)` or `tx <name> ()`
    let rest = line
        .strip_prefix("tx")
        .ok_or_else(|| ParseError::new(line_no, "expected `tx`"))?
        .trim();
    let mut env = HashMap::new();
    let (name, params) = if let Some((name_part, params_part)) = rest.split_once('(') {
        let name = name_part.trim();
        let inner = params_part
            .trim()
            .strip_suffix(')')
            .ok_or_else(|| ParseError::new(line_no, "tx params missing closing `)`"))?
            .trim();
        let mut params = Vec::new();
        if !inner.is_empty() {
            for (i, raw) in split_top_level_commas(inner).into_iter().enumerate() {
                let trimmed = raw.trim();
                let (pname, range_str) = if let Some((l, r)) = trimmed.split_once(':') {
                    (l.trim().to_string(), r.trim())
                } else {
                    (format!("p{i}"), trimmed)
                };
                env.insert(pname.clone(), ValRef(i as u16));
                let range = parse_interval(range_str, line_no)?;
                params.push(TxParam { name: pname, range });
            }
        }
        (name, params)
    } else {
        (rest, Vec::new())
    };
    if name.is_empty() {
        return Err(ParseError::new(line_no, "tx header missing name"));
    }
    Ok((
        TxDef {
            id: NominalId::from_label("tx", name),
            name: name.to_string(),
            params,
            ops: Vec::new(),
        },
        env,
    ))
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, ch) in s.char_indices() {
        match ch {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

pub fn parse_ty(s: &str, line_no: usize) -> Result<Ty, ParseError> {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('[') {
        let (dims_str, iv_str) = rest
            .split_once(']')
            .ok_or_else(|| ParseError::new(line_no, format!("unclosed `[` in type `{s}`")))?;
        let iv = parse_interval(iv_str.trim(), line_no)?;
        let dims: Vec<&str> = dims_str.split(',').map(str::trim).collect();
        match dims.as_slice() {
            [n] => Ok(Ty::Arr1(parse_dim(n, line_no)?, iv)),
            [h, w] => Ok(Ty::Arr2(parse_dim(h, line_no)?, parse_dim(w, line_no)?, iv)),
            _ => Err(ParseError::new(
                line_no,
                format!("unsupported array rank in type `{s}` (expected 1D or 2D)"),
            )),
        }
    } else {
        Ok(Ty::Int(parse_interval(s, line_no)?))
    }
}

fn parse_dim(s: &str, line_no: usize) -> Result<Dim, ParseError> {
    if s == "*" || s == "_" {
        Ok(Dim::Dyn)
    } else if let Ok(n) = s.parse::<usize>() {
        Ok(Dim::Const(n))
    } else if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        Ok(Dim::Sym(s.to_string()))
    } else {
        Err(ParseError::new(line_no, format!("invalid dimension `{s}`")))
    }
}

pub fn parse_interval(s: &str, line_no: usize) -> Result<Interval, ParseError> {
    match s {
        "i64" | "int" => Ok(Interval::FULL),
        "b1" | "bool" => Ok(Interval::BOOL),
        "u8" | "byte" => Ok(Interval::BYTE),
        _ => {
            if let Some((lo_s, hi_s)) = s.split_once("..") {
                let lo: i64 = lo_s
                    .trim()
                    .parse()
                    .map_err(|_| ParseError::new(line_no, format!("invalid interval lo `{s}`")))?;
                let hi: i64 = hi_s
                    .trim()
                    .parse()
                    .map_err(|_| ParseError::new(line_no, format!("invalid interval hi `{s}`")))?;
                Interval::new(lo, hi)
                    .ok_or_else(|| ParseError::new(line_no, format!("empty interval `{s}` (lo > hi)")))
            } else {
                Err(ParseError::new(
                    line_no,
                    format!("expected interval `lo..hi`, `i64`, `b1`, or `u8`, got `{s}`"),
                ))
            }
        }
    }
}

fn parse_state_item(schema: &mut StateSchema, line: &str, line_no: usize) -> Result<(), ParseError> {
    let p: Vec<&str> = line.split_whitespace().collect();
    match p.as_slice() {
        ["reg", name, range_s, init_s] => {
            let range = parse_interval(range_s, line_no)?;
            let init: i64 = init_s
                .parse()
                .map_err(|_| ParseError::new(line_no, format!("invalid reg init `{init_s}`")))?;
            if !range.contains(init) {
                return Err(ParseError::new(
                    line_no,
                    format!("reg `{name}` init {init} outside range {range}"),
                ));
            }
            schema.regs.push(RegDef {
                id: NominalId::from_label("reg", name),
                name: (*name).to_string(),
                range,
                init,
            });
            Ok(())
        }
        ["tbl", name, "cap", cap_s, "cols", cols_s] => {
            let cap = parse_usize(cap_s, line_no, "table cap")?;
            let cols = parse_usize(cols_s, line_no, "table cols")?;
            schema.tables.push(TableDef {
                id: NominalId::from_label("tbl", name),
                name: (*name).to_string(),
                cap,
                cols,
                col_names: Vec::new(),
            });
            Ok(())
        }
        _ if p.len() >= 5 && p[0] == "tbl" && p[2] == "cap" && line.contains('(') => {
            let name = p[1];
            let cap = parse_usize(p[3], line_no, "table cap")?;
            let (_, after_lparen) = line
                .split_once('(')
                .ok_or_else(|| ParseError::new(line_no, "expected `(` for named table columns"))?;
            let inner = after_lparen
                .trim()
                .strip_suffix(')')
                .ok_or_else(|| ParseError::new(line_no, "missing `)` in table columns"))?
                .trim();
            let col_names: Vec<String> = inner
                .split(',')
                .map(|c| c.trim().split_once(':').map_or(c.trim(), |(l, _)| l.trim()).to_string())
                .filter(|c| !c.is_empty())
                .collect();
            if col_names.is_empty() {
                return Err(ParseError::new(line_no, "table must declare at least 1 column"));
            }
            let cols = col_names.len();
            schema.tables.push(TableDef {
                id: NominalId::from_label("tbl", name),
                name: name.to_string(),
                cap,
                cols,
                col_names,
            });
            Ok(())
        }
        ["rel", name, "cap", cap_s, "arity", arity_s] => {
            let cap = parse_usize(cap_s, line_no, "rel cap")?;
            let arity = parse_usize(arity_s, line_no, "rel arity")?;
            if arity == 0 {
                return Err(ParseError::new(line_no, "rel arity must be >= 1"));
            }
            schema.rels.push(RelDef {
                id: NominalId::from_label("rel", name),
                name: (*name).to_string(),
                cap,
                arity,
            });
            Ok(())
        }
        ["queue", name, "cap", cap_s] => {
            let cap = parse_usize(cap_s, line_no, "queue cap")?;
            schema.queues.push(QueueDef {
                id: NominalId::from_label("queue", name),
                name: (*name).to_string(),
                cap,
            });
            Ok(())
        }
        _ => Err(ParseError::new(
            line_no,
            format!("invalid state item `{line}` (expected reg/tbl/rel/queue)"),
        )),
    }
}

fn split_binding<'a>(tokens: &'a [&'a str]) -> (Option<String>, &'a [&'a str]) {
    if tokens.len() >= 3 && tokens[1] == "=" {
        let lhs = tokens[0];
        let binding = if lhs.starts_with('@') {
            None
        } else {
            Some(lhs.to_string())
        };
        (binding, &tokens[2..])
    } else {
        (None, tokens)
    }
}

fn parse_fn_op(
    line: &str,
    env: &HashMap<String, ValRef>,
    line_no: usize,
) -> Result<(Option<String>, Op), ParseError> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let (binding, p) = split_binding(&tokens);
    let op_val = parse_fn_op_inner(p, env, line_no)?;
    Ok((binding, op_val))
}

fn parse_fn_op_inner(
    p: &[&str],
    env: &HashMap<String, ValRef>,
    line_no: usize,
) -> Result<Op, ParseError> {
    if p.len() == 1 {
        // Bare variable / literal shorthand for `id <val>` (e.g. final return value `v` or `0`).
        return Ok(Op::Id(parse_arg(env, p[0], line_no)?));
    }
    let op = p[0];
    if let Some(bin) = parse_binop(op) {
        expect_arity(p, 3, line_no)?;
        return Ok(Op::Bin {
            op: bin,
            a: parse_arg(env, p[1], line_no)?,
            b: parse_arg(env, p[2], line_no)?,
        });
    }
    if let Some(un) = parse_unop(op) {
        expect_arity(p, 2, line_no)?;
        return Ok(Op::Un {
            op: un,
            a: parse_arg(env, p[1], line_no)?,
        });
    }
    match op {
        "id" | "ret" | "const" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::Id(parse_arg(env, p[1], line_no)?))
        }
        "sel" => {
            expect_arity(p, 4, line_no)?;
            Ok(Op::Sel {
                cond: parse_arg(env, p[1], line_no)?,
                t: parse_arg(env, p[2], line_no)?,
                f: parse_arg(env, p[3], line_no)?,
            })
        }
        "iota" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::Iota(parse_arg(env, p[1], line_no)?))
        }
        "fill" => {
            expect_arity(p, 3, line_no)?;
            Ok(Op::Fill {
                len: parse_arg(env, p[1], line_no)?,
                val: parse_arg(env, p[2], line_no)?,
            })
        }
        "len" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::Len(parse_arg(env, p[1], line_no)?))
        }
        "rows" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::Rows(parse_arg(env, p[1], line_no)?))
        }
        "cols" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::Cols(parse_arg(env, p[1], line_no)?))
        }
        "at" => {
            if p.len() == 3 {
                Ok(Op::At {
                    arr: parse_arg(env, p[1], line_no)?,
                    idx: parse_arg(env, p[2], line_no)?,
                    default: Arg::Lit(0),
                })
            } else if p.len() == 4 {
                Ok(Op::At {
                    arr: parse_arg(env, p[1], line_no)?,
                    idx: parse_arg(env, p[2], line_no)?,
                    default: parse_arg(env, p[3], line_no)?,
                })
            } else {
                Err(ParseError::new(line_no, "at expects: at <arr> <idx> [default]"))
            }
        }
        "at2" => {
            if p.len() == 4 {
                Ok(Op::At2 {
                    arr: parse_arg(env, p[1], line_no)?,
                    r: parse_arg(env, p[2], line_no)?,
                    c: parse_arg(env, p[3], line_no)?,
                    default: Arg::Lit(0),
                })
            } else if p.len() == 5 {
                Ok(Op::At2 {
                    arr: parse_arg(env, p[1], line_no)?,
                    r: parse_arg(env, p[2], line_no)?,
                    c: parse_arg(env, p[3], line_no)?,
                    default: parse_arg(env, p[4], line_no)?,
                })
            } else {
                Err(ParseError::new(
                    line_no,
                    "at2 expects: at2 <arr> <r> <c> [default]",
                ))
            }
        }
        "slice" => {
            expect_arity(p, 4, line_no)?;
            Ok(Op::Slice {
                arr: parse_arg(env, p[1], line_no)?,
                start: parse_arg(env, p[2], line_no)?,
                len: parse_arg(env, p[3], line_no)?,
            })
        }
        "shift1" => {
            expect_arity(p, 4, line_no)?;
            Ok(Op::Shift1 {
                arr: parse_arg(env, p[1], line_no)?,
                delta: parse_i64(p[2], line_no, "shift1 delta")?,
                fill: parse_arg(env, p[3], line_no)?,
            })
        }
        "shift2" => {
            expect_arity(p, 5, line_no)?;
            Ok(Op::Shift2 {
                arr: parse_arg(env, p[1], line_no)?,
                dr: parse_i64(p[2], line_no, "shift2 dr")?,
                dc: parse_i64(p[3], line_no, "shift2 dc")?,
                fill: parse_arg(env, p[4], line_no)?,
            })
        }
        "win_sum1" => {
            expect_arity(p, 3, line_no)?;
            Ok(Op::WinSum1 {
                width: parse_usize(p[1], line_no, "win_sum1 width")?,
                arr: parse_arg(env, p[2], line_no)?,
            })
        }
        "win_sum2" => {
            expect_arity(p, 4, line_no)?;
            Ok(Op::WinSum2 {
                kh: parse_usize(p[1], line_no, "win_sum2 kh")?,
                kw: parse_usize(p[2], line_no, "win_sum2 kw")?,
                arr: parse_arg(env, p[3], line_no)?,
            })
        }
        "rev" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::Rev(parse_arg(env, p[1], line_no)?))
        }
        "sort" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::Sort(parse_arg(env, p[1], line_no)?))
        }
        "keep" => {
            expect_arity(p, 3, line_no)?;
            Ok(Op::Keep {
                mask: parse_arg(env, p[1], line_no)?,
                arr: parse_arg(env, p[2], line_no)?,
            })
        }
        "where" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::Where(parse_arg(env, p[1], line_no)?))
        }
        "hist" => {
            expect_arity(p, 3, line_no)?;
            Ok(Op::Hist {
                arr: parse_arg(env, p[1], line_no)?,
                bins: parse_arg(env, p[2], line_no)?,
            })
        }
        "sum" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::Sum(parse_arg(env, p[1], line_no)?))
        }
        "sum_rows" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::SumRows(parse_arg(env, p[1], line_no)?))
        }
        "sum_cols" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::SumCols(parse_arg(env, p[1], line_no)?))
        }
        "prod" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::Prod(parse_arg(env, p[1], line_no)?))
        }
        "amin" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::Amin(parse_arg(env, p[1], line_no)?))
        }
        "amax" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::Amax(parse_arg(env, p[1], line_no)?))
        }
        "scan_add" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::ScanAdd(parse_arg(env, p[1], line_no)?))
        }
        "scan_max" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::ScanMax(parse_arg(env, p[1], line_no)?))
        }
        "scan_min" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::ScanMin(parse_arg(env, p[1], line_no)?))
        }
        "dot" => {
            expect_arity(p, 3, line_no)?;
            Ok(Op::Dot {
                a: parse_arg(env, p[1], line_no)?,
                b: parse_arg(env, p[2], line_no)?,
            })
        }
        "matmul" => {
            expect_arity(p, 3, line_no)?;
            Ok(Op::Matmul {
                a: parse_arg(env, p[1], line_no)?,
                b: parse_arg(env, p[2], line_no)?,
            })
        }
        "map" => {
            expect_arity(p, 3, line_no)?;
            Ok(Op::Map {
                func: p[1].to_string(),
                arr: parse_arg(env, p[2], line_no)?,
            })
        }
        "zip" => {
            expect_arity(p, 4, line_no)?;
            Ok(Op::Zip {
                func: p[1].to_string(),
                a: parse_arg(env, p[2], line_no)?,
                b: parse_arg(env, p[3], line_no)?,
            })
        }
        "fold" => {
            expect_arity(p, 4, line_no)?;
            Ok(Op::Fold {
                func: p[1].to_string(),
                init: parse_arg(env, p[2], line_no)?,
                arr: parse_arg(env, p[3], line_no)?,
            })
        }
        "scan" => {
            expect_arity(p, 4, line_no)?;
            Ok(Op::Scan {
                func: p[1].to_string(),
                init: parse_arg(env, p[2], line_no)?,
                arr: parse_arg(env, p[3], line_no)?,
            })
        }
        "gen" => {
            expect_arity(p, 3, line_no)?;
            Ok(Op::Gen {
                func: p[1].to_string(),
                len: parse_arg(env, p[2], line_no)?,
            })
        }
        "gen2" => {
            expect_arity(p, 4, line_no)?;
            Ok(Op::Gen2 {
                func: p[1].to_string(),
                rows: parse_arg(env, p[2], line_no)?,
                cols: parse_arg(env, p[3], line_no)?,
            })
        }
        "fix" => {
            expect_arity(p, 4, line_no)?;
            Ok(Op::Fix {
                max_steps: parse_usize(p[1], line_no, "fix max_steps")?,
                func: p[2].to_string(),
                init: parse_arg(env, p[3], line_no)?,
            })
        }
        "call" => {
            if p.len() < 2 {
                return Err(ParseError::new(line_no, "call expects: call <fn> [args...]"));
            }
            let args = p[2..]
                .iter()
                .map(|a| parse_arg(env, a, line_no))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Op::Call {
                func: p[1].to_string(),
                args,
            })
        }
        "const_get" => {
            expect_arity(p, 3, line_no)?;
            Ok(Op::ConstGet {
                name: p[1].to_string(),
                idx: parse_arg(env, p[2], line_no)?,
            })
        }
        "const_len" => {
            expect_arity(p, 2, line_no)?;
            Ok(Op::ConstLen {
                name: p[1].to_string(),
            })
        }
        _ => Err(ParseError::new(line_no, format!("unknown fn op `{op}`"))),
    }
}

fn state_reg_names_opt(state: Option<&StateSchema>) -> std::collections::HashSet<String> {
    state
        .map(|s| s.regs.iter().map(|r| r.name.clone()).collect())
        .unwrap_or_default()
}

/// Canonical zero-IR desugaring of `return <expr>` inside `tx` blocks:
/// strips a leading `return` keyword so `<expr>` lowers identically to a bare tx expression.
fn strip_tx_return<'a>(
    stmt: &'a str,
    env: &HashMap<String, ValRef>,
    reg_names: &std::collections::HashSet<String>,
    line_no: usize,
) -> Result<&'a str, ParseError> {
    let Some(rest) = stmt.strip_prefix("return") else {
        return Ok(stmt);
    };
    if rest.is_empty() {
        if env.contains_key("return") || reg_names.contains("return") {
            return Ok(stmt);
        }
        return Err(ParseError::new(
            line_no,
            "`return` in `tx` requires an expression: `return <expr>`",
        ));
    }
    if rest.starts_with(char::is_whitespace) || rest.starts_with('(') {
        let expr = rest.trim();
        if !expr.is_empty() && !expr.split_whitespace().next().is_some_and(is_assign_op) {
            return Ok(expr);
        }
    }
    Ok(stmt)
}

/// Desugars register assignments (`phase = 1`, `released += balance`, `balance -= amt`,
/// `flags |= mask`, `flags &= mask`, `flags ^= mask`, `bits <<= n`, `bits >>= n`)
/// and compound local assignments inside `tx` blocks into canonical `reg_set` / infix form.
fn desugar_tx_reg_stmt(
    stmt: &str,
    reg_names: &std::collections::HashSet<String>,
    param_names: &std::collections::HashSet<&str>,
) -> String {
    let mut ws = stmt.split_whitespace();
    let Some(lhs) = ws.next() else {
        return stmt.to_string();
    };
    let Some(op) = ws.next() else {
        return stmt.to_string();
    };
    let rest: Vec<&str> = ws.collect();
    if rest.is_empty() {
        return stmt.to_string();
    }
    let rhs = rest.join(" ");
    let is_reg = reg_names.contains(lhs) && !param_names.contains(lhs);
    match op {
        "+=" | "-=" | "*=" | "|=" | "&=" | "^=" | "<<=" | ">>=" => {
            let bin = &op[..op.len() - 1];
            let rhs_wrapped = if rhs.contains(' ') {
                format!("({rhs})")
            } else {
                rhs
            };
            if is_reg {
                format!("reg_set {lhs} ({lhs} {bin} {rhs_wrapped})")
            } else {
                format!("{lhs} = {lhs} {bin} {rhs_wrapped}")
            }
        }
        "=" if is_reg => {
            // Preserve legacy `x = reg_get x` local binding idioms verbatim.
            if rest.len() == 2 && rest[0] == "reg_get" && rest[1] == lhs {
                stmt.to_string()
            } else if rhs.contains(' ') {
                format!("reg_set {lhs} ({rhs})")
            } else {
                format!("reg_set {lhs} {rhs}")
            }
        }
        _ => stmt.to_string(),
    }
}

const VALID_INV_FORMS: &str = "valid inv forms: inv [name] expr <expr> | inv [name] no_dangling <rel> <side> <tbl> | inv [name] col_implies_no_rel <tbl> <col> <val> <rel> <side> | inv [name] reg_bound <reg> <cmp> <val> | inv [name] count_bound <tbl|rel|queue> <name> <cmp> <val> | inv [name] count_eq <tbl|rel|queue> <name> <reg>";

fn format_declared_cols(tbl: &TableDef) -> String {
    if tbl.col_names.is_empty() {
        format!(
            "table '{}' has {} unnamed column(s) (use index 0..{})",
            tbl.name,
            tbl.cols,
            tbl.cols.saturating_sub(1)
        )
    } else {
        let list = tbl
            .col_names
            .iter()
            .enumerate()
            .map(|(i, n)| format!("{n} ({i})"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("declared columns: {list}")
    }
}

/// Resolves a `tbl` column reference (`0`, `1`, ... or a declared column name) to a canonical
/// numeric index (`col_name: None`) when `table` is declared in `state`.
/// Defers as `(0, Some(col_s))` only when `table` is not yet declared in `state` (e.g. a
/// multi-file project where `schema.ultra` is parsed separately).
pub(crate) fn resolve_table_col(
    state: Option<&StateSchema>,
    table: &str,
    col_s: &str,
    line_no: usize,
) -> Result<(usize, Option<String>), ParseError> {
    if let Ok(idx) = col_s.parse::<usize>() {
        return Ok((idx, None));
    }
    if let Some(schema) = state
        && let Some(tbl) = schema.tables.iter().find(|t| t.name == table)
    {
        if let Some(idx) = tbl.col_names.iter().position(|c| c == col_s) {
            return Ok((idx, None));
        }
        return Err(ParseError::new(
            line_no,
            format!(
                "unknown column '{col_s}' on table '{table}'; {}",
                format_declared_cols(tbl)
            ),
        ));
    }
    Ok((0, Some(col_s.to_string())))
}

fn resolve_deferred_io_table_cols(
    stmts: &mut [crate::IoStmt],
    state: &StateSchema,
    line_no: usize,
) -> Result<(), ParseError> {
    for stmt in stmts {
        match stmt {
            crate::IoStmt::Let { expr, .. }
            | crate::IoStmt::Set { expr, .. }
            | crate::IoStmt::Expr(expr)
            | crate::IoStmt::Return { expr: Some(expr) } => {
                if let crate::IoExpr::TblGet {
                    table,
                    col,
                    col_name,
                    ..
                } = expr
                    && let Some(cname) = col_name.as_deref()
                    && state.tables.iter().any(|t| t.name == *table)
                {
                    let (idx, resolved_name) =
                        resolve_table_col(Some(state), table, cname, line_no)?;
                    *col = idx;
                    *col_name = resolved_name;
                }
            }
            crate::IoStmt::If {
                body, else_body, ..
            } => {
                resolve_deferred_io_table_cols(body, state, line_no)?;
                resolve_deferred_io_table_cols(else_body, state, line_no)?;
            }
            crate::IoStmt::While { body, .. }
            | crate::IoStmt::ForRange { body, .. }
            | crate::IoStmt::ForTbl { body, .. } => {
                resolve_deferred_io_table_cols(body, state, line_no)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn resolve_deferred_table_cols(module: &mut Module, line_no: usize) -> Result<(), ParseError> {
    let Some(state) = module.state.clone() else {
        return Ok(());
    };
    for tx in &mut module.txs {
        for op in &mut tx.ops {
            if let TxOp::TblGet {
                table,
                col,
                col_name,
                ..
            } = op
                && let Some(cname) = col_name.as_deref()
                && state.tables.iter().any(|t| t.name == *table)
            {
                let (idx, resolved_name) =
                    resolve_table_col(Some(&state), table, cname, line_no)?;
                *col = idx;
                *col_name = resolved_name;
            }
        }
    }
    for inv in &mut module.invs {
        match &mut inv.kind {
            InvKind::ColImpliesNoRel {
                table,
                col,
                col_name,
                ..
            } => {
                if let Some(cname) = col_name.as_deref()
                    && state.tables.iter().any(|t| t.name == *table)
                {
                    let (idx, resolved_name) =
                        resolve_table_col(Some(&state), table, cname, line_no)?;
                    *col = idx;
                    *col_name = resolved_name;
                }
            }
            InvKind::Expr { ops } => {
                for op in ops {
                    if let TxOp::TblGet {
                        table,
                        col,
                        col_name,
                        ..
                    } = op
                        && let Some(cname) = col_name.as_deref()
                        && state.tables.iter().any(|t| t.name == *table)
                    {
                        let (idx, resolved_name) =
                            resolve_table_col(Some(&state), table, cname, line_no)?;
                        *col = idx;
                        *col_name = resolved_name;
                    }
                }
            }
            _ => {}
        }
    }
    for io in module.ios.iter_mut().chain(module.tests.iter_mut()) {
        resolve_deferred_io_table_cols(&mut io.body, &state, line_no)?;
    }
    Ok(())
}

fn is_resolvable_tx_arg(
    env: &HashMap<String, ValRef>,
    reg_names: &std::collections::HashSet<String>,
    tok: &str,
) -> bool {
    parse_arg(env, tok, 0).is_ok() || reg_names.contains(tok)
}

/// Zero-IR desugaring of single-column table update (`tbl_set <tbl> <id> <col> <val>`):
/// preserves all untouched columns via `TblGet` and writes the full row via `TblPut`.
fn desugar_tbl_set(
    tbl: &TableDef,
    id: Arg,
    col_idx: usize,
    val: Arg,
    ops: &mut Vec<TxOp>,
    param_count: usize,
) -> TxOp {
    let mut cols = Vec::with_capacity(tbl.cols);
    for j in 0..tbl.cols {
        if j == col_idx {
            cols.push(val);
        } else {
            let slot = ValRef((param_count + ops.len()) as u16);
            ops.push(TxOp::TblGet {
                table: tbl.name.clone(),
                id,
                col: j,
                col_name: None,
            });
            cols.push(Arg::Ref(slot));
        }
    }
    TxOp::TblPut {
        table: tbl.name.clone(),
        id,
        cols,
    }
}

fn parse_tx_arg(
    env: &HashMap<String, ValRef>,
    reg_names: &std::collections::HashSet<String>,
    ops: &mut Vec<TxOp>,
    param_count: usize,
    tok: &str,
    line_no: usize,
) -> Result<Arg, ParseError> {
    if let Ok(a) = parse_arg(env, tok, line_no) {
        return Ok(a);
    }
    if reg_names.contains(tok) {
        let slot = ValRef((param_count + ops.len()) as u16);
        ops.push(TxOp::RegGet {
            reg: tok.to_string(),
        });
        return Ok(Arg::Ref(slot));
    }
    parse_arg(env, tok, line_no)
}

fn parse_tx_op(
    line: &str,
    env: &HashMap<String, ValRef>,
    reg_names: &std::collections::HashSet<String>,
    state: Option<&StateSchema>,
    ops: &mut Vec<TxOp>,
    param_count: usize,
    line_no: usize,
) -> Result<(Option<String>, TxOp), ParseError> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let (binding, p) = split_binding(&tokens);
    let op_val = parse_tx_op_inner(p, env, reg_names, state, ops, param_count, line_no)?;
    Ok((binding, op_val))
}

fn parse_tx_op_inner(
    p: &[&str],
    env: &HashMap<String, ValRef>,
    reg_names: &std::collections::HashSet<String>,
    state: Option<&StateSchema>,
    ops: &mut Vec<TxOp>,
    param_count: usize,
    line_no: usize,
) -> Result<TxOp, ParseError> {
    if p.len() == 1
        && !matches!(
            p[0],
            "reg_get" | "tbl_count" | "rel_count" | "q_len" | "q_full" | "q_peek" | "q_pop"
        )
    {
        return Ok(TxOp::Id(parse_tx_arg(
            env,
            reg_names,
            ops,
            param_count,
            p[0],
            line_no,
        )?));
    }
    let op = p[0];
    if let Some(bin) = parse_binop(op) {
        expect_arity(p, 3, line_no)?;
        let a = parse_tx_arg(env, reg_names, ops, param_count, p[1], line_no)?;
        let b = parse_tx_arg(env, reg_names, ops, param_count, p[2], line_no)?;
        return Ok(TxOp::Bin { op: bin, a, b });
    }
    if let Some(un) = parse_unop(op) {
        expect_arity(p, 2, line_no)?;
        let a = parse_tx_arg(env, reg_names, ops, param_count, p[1], line_no)?;
        return Ok(TxOp::Un { op: un, a });
    }
    match op {
        "id" | "ret" | "const" => {
            expect_arity(p, 2, line_no)?;
            Ok(TxOp::Id(parse_tx_arg(
                env,
                reg_names,
                ops,
                param_count,
                p[1],
                line_no,
            )?))
        }
        "sel" => {
            expect_arity(p, 4, line_no)?;
            let cond = parse_tx_arg(env, reg_names, ops, param_count, p[1], line_no)?;
            let t = parse_tx_arg(env, reg_names, ops, param_count, p[2], line_no)?;
            let f = parse_tx_arg(env, reg_names, ops, param_count, p[3], line_no)?;
            Ok(TxOp::Sel { cond, t, f })
        }
        "reg_get" => {
            expect_arity(p, 2, line_no)?;
            Ok(TxOp::RegGet {
                reg: p[1].to_string(),
            })
        }
        "reg_set" => {
            expect_arity(p, 3, line_no)?;
            Ok(TxOp::RegSet {
                reg: p[1].to_string(),
                val: parse_tx_arg(env, reg_names, ops, param_count, p[2], line_no)?,
            })
        }
        "tbl_has" => {
            expect_arity(p, 3, line_no)?;
            Ok(TxOp::TblHas {
                table: p[1].to_string(),
                id: parse_tx_arg(env, reg_names, ops, param_count, p[2], line_no)?,
            })
        }
        "tbl_get" => {
            expect_arity(p, 4, line_no)?;
            let (col, col_name) = resolve_table_col(state, p[1], p[3], line_no)?;
            Ok(TxOp::TblGet {
                table: p[1].to_string(),
                id: parse_tx_arg(env, reg_names, ops, param_count, p[2], line_no)?,
                col,
                col_name,
            })
        }
        "tbl_set" => {
            expect_arity(p, 5, line_no)?;
            let Some(tbl) = state.and_then(|s| s.tables.iter().find(|t| t.name == p[1])) else {
                return Err(ParseError::new(
                    line_no,
                    format!(
                        "unknown table '{}' in `tbl_set` (declare `tbl {} ...` in a preceding `state` block)",
                        p[1], p[1]
                    ),
                ));
            };
            let (col_idx, _) = resolve_table_col(state, p[1], p[3], line_no)?;
            if col_idx >= tbl.cols {
                return Err(ParseError::new(
                    line_no,
                    format!(
                        "column index {col_idx} out of bounds on table '{}'; {}",
                        tbl.name,
                        format_declared_cols(tbl)
                    ),
                ));
            }
            let id = parse_tx_arg(env, reg_names, ops, param_count, p[2], line_no)?;
            let val = parse_tx_arg(env, reg_names, ops, param_count, p[4], line_no)?;
            Ok(desugar_tbl_set(tbl, id, col_idx, val, ops, param_count))
        }
        "tbl_put" => {
            if p.len() < 3 {
                return Err(ParseError::new(
                    line_no,
                    "tbl_put expects: tbl_put <tbl> <id> [c0 c1 ...] OR tbl_put <tbl> <id> <col_name> <val>",
                ));
            }
            if p.len() == 5
                && let Some(tbl) = state.and_then(|s| s.tables.iter().find(|t| t.name == p[1]))
                && (tbl.cols == 1 || !is_resolvable_tx_arg(env, reg_names, p[3]))
            {
                if let Some(col_idx) = tbl.col_names.iter().position(|c| c == p[3]) {
                    let id = parse_tx_arg(env, reg_names, ops, param_count, p[2], line_no)?;
                    let val = parse_tx_arg(env, reg_names, ops, param_count, p[4], line_no)?;
                    return Ok(desugar_tbl_set(tbl, id, col_idx, val, ops, param_count));
                }
                if !tbl.col_names.is_empty() && !is_resolvable_tx_arg(env, reg_names, p[3]) {
                    return Err(ParseError::new(
                        line_no,
                        format!(
                            "unknown column '{}' on table '{}'; {}",
                            p[3],
                            tbl.name,
                            format_declared_cols(tbl)
                        ),
                    ));
                }
            }
            let id = parse_tx_arg(env, reg_names, ops, param_count, p[2], line_no)?;
            let mut cols = Vec::with_capacity(p.len() - 3);
            for a in &p[3..] {
                cols.push(parse_tx_arg(env, reg_names, ops, param_count, a, line_no)?);
            }
            Ok(TxOp::TblPut {
                table: p[1].to_string(),
                id,
                cols,
            })
        }
        "tbl_del" => {
            expect_arity(p, 3, line_no)?;
            Ok(TxOp::TblDel {
                table: p[1].to_string(),
                id: parse_tx_arg(env, reg_names, ops, param_count, p[2], line_no)?,
            })
        }
        "tbl_count" => {
            expect_arity(p, 2, line_no)?;
            Ok(TxOp::TblCount {
                table: p[1].to_string(),
            })
        }
        "rel_has" => {
            if p.len() < 3 {
                return Err(ParseError::new(line_no, "rel_has expects: rel_has <rel> <v0...>"));
            }
            let mut vals = Vec::with_capacity(p.len() - 2);
            for a in &p[2..] {
                vals.push(parse_tx_arg(env, reg_names, ops, param_count, a, line_no)?);
            }
            Ok(TxOp::RelHas {
                rel: p[1].to_string(),
                vals,
            })
        }
        "rel_add" => {
            if p.len() < 3 {
                return Err(ParseError::new(line_no, "rel_add expects: rel_add <rel> <v0...>"));
            }
            let mut vals = Vec::with_capacity(p.len() - 2);
            for a in &p[2..] {
                vals.push(parse_tx_arg(env, reg_names, ops, param_count, a, line_no)?);
            }
            Ok(TxOp::RelAdd {
                rel: p[1].to_string(),
                vals,
            })
        }
        "rel_del" => {
            if p.len() < 3 {
                return Err(ParseError::new(line_no, "rel_del expects: rel_del <rel> <v0...>"));
            }
            let mut vals = Vec::with_capacity(p.len() - 2);
            for a in &p[2..] {
                vals.push(parse_tx_arg(env, reg_names, ops, param_count, a, line_no)?);
            }
            Ok(TxOp::RelDel {
                rel: p[1].to_string(),
                vals,
            })
        }
        "rel_del_where" => {
            expect_arity(p, 4, line_no)?;
            Ok(TxOp::RelDelWhere {
                rel: p[1].to_string(),
                col: parse_usize(p[2], line_no, "rel_del_where col")?,
                val: parse_tx_arg(env, reg_names, ops, param_count, p[3], line_no)?,
            })
        }
        "rel_count" => {
            expect_arity(p, 2, line_no)?;
            Ok(TxOp::RelCount {
                rel: p[1].to_string(),
            })
        }
        "q_len" => {
            expect_arity(p, 2, line_no)?;
            Ok(TxOp::QLen {
                queue: p[1].to_string(),
            })
        }
        "q_full" => {
            expect_arity(p, 2, line_no)?;
            Ok(TxOp::QFull {
                queue: p[1].to_string(),
            })
        }
        "q_push" => {
            expect_arity(p, 3, line_no)?;
            Ok(TxOp::QPush {
                queue: p[1].to_string(),
                val: parse_tx_arg(env, reg_names, ops, param_count, p[2], line_no)?,
            })
        }
        "q_peek" => {
            expect_arity(p, 2, line_no)?;
            Ok(TxOp::QPeek {
                queue: p[1].to_string(),
            })
        }
        "q_pop" => {
            expect_arity(p, 2, line_no)?;
            Ok(TxOp::QPop {
                queue: p[1].to_string(),
            })
        }
        "guard" => {
            expect_arity(p, 2, line_no)?;
            Ok(TxOp::Guard(parse_tx_arg(
                env,
                reg_names,
                ops,
                param_count,
                p[1],
                line_no,
            )?))
        }
        "emit" => {
            expect_arity(p, 3, line_no)?;
            Ok(TxOp::Emit {
                tag: parse_i64(p[1], line_no, "emit tag")?,
                val: parse_tx_arg(env, reg_names, ops, param_count, p[2], line_no)?,
            })
        }
        "call" => {
            if p.len() < 2 {
                return Err(ParseError::new(line_no, "call expects: call <fn> [args...]"));
            }
            let mut args = Vec::with_capacity(p.len() - 2);
            for a in &p[2..] {
                args.push(parse_tx_arg(env, reg_names, ops, param_count, a, line_no)?);
            }
            Ok(TxOp::CallFn {
                func: p[1].to_string(),
                args,
            })
        }
        "const_get" => {
            expect_arity(p, 3, line_no)?;
            Ok(TxOp::ConstGet {
                name: p[1].to_string(),
                idx: parse_tx_arg(env, reg_names, ops, param_count, p[2], line_no)?,
            })
        }
        "const_len" => {
            expect_arity(p, 2, line_no)?;
            Ok(TxOp::ConstLen {
                name: p[1].to_string(),
            })
        }
        _ => Err(ParseError::new(line_no, format!("unknown tx op `{op}`"))),
    }
}

fn parse_struct_field_spec(
    spec: &str,
    line_no: usize,
) -> Result<(String, crate::FieldTy), ParseError> {
    let (fname, fty) = if let Some((l, r)) = spec.split_once(':') {
        let ty = match r.trim() {
            "u8" => crate::FieldTy::U8,
            "i32" | "u32" => crate::FieldTy::I32,
            "i64" | "int" | "ptr" => crate::FieldTy::I64,
            other => {
                return Err(ParseError::new(
                    line_no,
                    format!("unknown struct field type `{other}` (expected u8, i32, or i64)"),
                ));
            }
        };
        (l.trim(), ty)
    } else {
        (spec.trim(), crate::FieldTy::I64)
    };
    if fname.is_empty() || !fname.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(ParseError::new(
            line_no,
            format!("invalid struct field name `{fname}`"),
        ));
    }
    Ok((fname.to_string(), fty))
}

fn build_struct_def(
    name: String,
    raw_fields: Vec<(String, crate::FieldTy)>,
    line_no: usize,
) -> Result<crate::StructDef, ParseError> {
    let mut fields = Vec::with_capacity(raw_fields.len());
    let mut offset = 0usize;
    let mut max_align = 1usize;
    for (fname, ty) in raw_fields {
        if fields.iter().any(|f: &crate::StructField| f.name == fname) {
            return Err(ParseError::new(
                line_no,
                format!("duplicate field `{fname}` in struct `{name}`"),
            ));
        }
        let align = ty.align();
        max_align = max_align.max(align);
        let rem = offset % align;
        if rem != 0 {
            offset += align - rem;
        }
        fields.push(crate::StructField {
            name: fname,
            ty,
            offset,
        });
        offset += ty.size();
    }
    let rem = offset % max_align;
    if rem != 0 {
        offset += max_align - rem;
    }
    Ok(crate::StructDef {
        name,
        fields,
        size: offset.max(1),
    })
}

fn parse_struct_start(
    line: &str,
    line_no: usize,
    module: &mut Module,
    section: &mut Section,
) -> Result<(), ParseError> {
    let rest = line
        .strip_prefix("struct")
        .ok_or_else(|| ParseError::new(line_no, "expected `struct`"))?
        .trim();
    if let Some((name_part, fields_part)) = rest.split_once('(') {
        let name = name_part.trim();
        let inner = fields_part
            .trim()
            .strip_suffix(')')
            .ok_or_else(|| ParseError::new(line_no, "struct field list missing `)`"))?
            .trim();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(ParseError::new(line_no, format!("invalid struct name `{name}`")));
        }
        let mut raw = Vec::new();
        for part in inner.split(',') {
            let p = part.trim();
            if !p.is_empty() {
                raw.push(parse_struct_field_spec(p, line_no)?);
            }
        }
        if raw.is_empty() {
            return Err(ParseError::new(
                line_no,
                format!("struct `{name}` must declare at least one field"),
            ));
        }
        module
            .structs
            .push(build_struct_def(name.to_string(), raw, line_no)?);
    } else {
        let name = rest.trim();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(ParseError::new(
                line_no,
                "expected: struct <Name> (f1, f2:i32, ...) or multi-line `struct <Name>`",
            ));
        }
        *section = Section::Struct(name.to_string(), Vec::new());
    }
    Ok(())
}

fn parse_protocol_start(
    line: &str,
    line_no: usize,
    section: &mut Section,
) -> Result<(), ParseError> {
    let rest = line
        .strip_prefix("protocol")
        .ok_or_else(|| ParseError::new(line_no, "expected `protocol`"))?
        .trim();
    let parts: Vec<&str> = rest.split_whitespace().collect();
    if parts.len() != 1 || !is_valid_ident(parts[0]) {
        return Err(ParseError::new(
            line_no,
            "expected: protocol <Name>",
        ));
    }
    *section = Section::Protocol(parts[0].to_string(), Vec::new());
    Ok(())
}

fn parse_proto_ty(s: &str, line_no: usize) -> Result<ProtoTy, ParseError> {
    let t = s.trim();
    match t {
        "i64" | "int" => Ok(ProtoTy::I64),
        "bool" | "b1" => Ok(ProtoTy::Bool),
        "bytes" => Ok(ProtoTy::Bytes),
        "vec" => Ok(ProtoTy::Vec),
        "map" => Ok(ProtoTy::Map),
        _ => {
            if let Some(proto_name) = crate::parse_actor_ref_type(t) {
                Ok(ProtoTy::ActorRef(proto_name.to_string()))
            } else {
                Err(ParseError::new(
                    line_no,
                    format!(
                        "unknown protocol field/return type `{t}` (expected i64, bool, bytes, vec, map, or Ref<Proto>/ActorRef<Proto>)"
                    ),
                ))
            }
        }
    }
}

fn parse_protocol_variant_line(
    line: &str,
    line_no: usize,
    variants: &mut Vec<ProtocolVariant>,
) -> Result<(), ParseError> {
    let (lhs_raw, ret_ty) = if let Some((before, after)) = line.split_once("->") {
        let rt_str = after.trim();
        if rt_str.is_empty() || rt_str.contains("->") || rt_str.split_whitespace().count() != 1 {
            return Err(ParseError::new(
                line_no,
                format!("invalid return type in protocol variant `{line}` (expected `-> <type>`)"),
            ));
        }
        (before.trim(), Some(parse_proto_ty(rt_str, line_no)?))
    } else {
        (line.trim(), None)
    };

    let raw_toks: Vec<&str> = lhs_raw.split_whitespace().collect();
    if raw_toks.is_empty() {
        return Err(ParseError::new(
            line_no,
            "expected protocol variant: <VariantName> [field:type ...] [-> ret_type]",
        ));
    }
    let variant_name = raw_toks[0];
    if !is_valid_ident(variant_name) {
        return Err(ParseError::new(
            line_no,
            format!("invalid protocol variant name `{variant_name}`"),
        ));
    }
    if variants.iter().any(|v| v.name == variant_name) {
        return Err(ParseError::new(
            line_no,
            format!("duplicate protocol variant `{variant_name}`"),
        ));
    }

    // Merge optional whitespace around `:` (supports both `acct:i64` and `acct: i64`).
    let mut field_specs: Vec<String> = Vec::new();
    let mut idx = 1usize;
    while idx < raw_toks.len() {
        let tok = raw_toks[idx];
        if tok.ends_with(':') && idx + 1 < raw_toks.len() {
            field_specs.push(format!("{tok}{}", raw_toks[idx + 1]));
            idx += 2;
        } else {
            field_specs.push(tok.to_string());
            idx += 1;
        }
    }

    if field_specs.len() > 2 {
        return Err(ParseError::new(
            line_no,
            format!(
                "protocol variant `{variant_name}` has {} fields; actor mailboxes carry at most 2 payload fields",
                field_specs.len()
            ),
        ));
    }

    let mut fields = Vec::with_capacity(field_specs.len());
    for spec in field_specs {
        let Some((fname, fty)) = spec.split_once(':') else {
            return Err(ParseError::new(
                line_no,
                format!(
                    "protocol variant `{variant_name}` field `{spec}` must have form `name:type` (e.g. `acct:i64`)"
                ),
            ));
        };
        let fname = fname.trim();
        let fty = fty.trim();
        if !is_valid_ident(fname) {
            return Err(ParseError::new(
                line_no,
                format!("invalid field name `{fname}` in protocol variant `{variant_name}`"),
            ));
        }
        if fields.iter().any(|f: &ProtocolField| f.name == fname) {
            return Err(ParseError::new(
                line_no,
                format!("duplicate field `{fname}` in protocol variant `{variant_name}`"),
            ));
        }
        fields.push(ProtocolField {
            name: fname.to_string(),
            ty: parse_proto_ty(fty, line_no)?,
        });
    }

    let tag = variants.len() as i64;
    variants.push(ProtocolVariant {
        name: variant_name.to_string(),
        tag,
        fields,
        ret_ty,
    });
    Ok(())
}

fn parse_const_start(
    line: &str,
    line_no: usize,
    module: &mut Module,
    section: &mut Section,
) -> Result<(), ParseError> {
    let rest = line
        .strip_prefix("const")
        .ok_or_else(|| ParseError::new(line_no, "expected: const <NAME> = [v0, v1, ...]"))?
        .trim();
    let (name_part, rhs) = rest
        .split_once('=')
        .ok_or_else(|| ParseError::new(line_no, "expected: const <NAME> = [v0, v1, ...]"))?;
    let name = name_part.trim();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return Err(ParseError::new(
            line_no,
            format!("invalid const name `{name}`"),
        ));
    }
    let rhs = rhs.trim();
    let Some(after_open) = rhs.strip_prefix('[') else {
        return Err(ParseError::new(
            line_no,
            "const value must be a bracketed list: const NAME = [v0, v1, ...]",
        ));
    };
    let mut vals = Vec::new();
    let closed = parse_const_items(after_open, &mut vals, line_no)?;
    if closed {
        if vals.is_empty() {
            return Err(ParseError::new(
                line_no,
                format!("const `{name}` must contain at least one value"),
            ));
        }
        module.consts.push(crate::ConstDef {
            name: name.to_string(),
            values: vals,
        });
    } else {
        *section = Section::Const(name.to_string(), vals);
    }
    Ok(())
}

fn parse_const_atom(tok: &str, line_no: usize) -> Result<i64, ParseError> {
    if tok.len() >= 3 && tok.starts_with('\'') && tok.ends_with('\'') {
        let inner = &tok[1..tok.len() - 1];
        let b = match inner {
            "\\n" => b'\n',
            "\\r" => b'\r',
            "\\t" => b'\t',
            "\\0" => 0u8,
            "\\\\" => b'\\',
            "\\'" => b'\'',
            "\\\"" => b'"',
            s if s.len() == 1 => s.as_bytes()[0],
            _ => {
                return Err(ParseError::new(
                    line_no,
                    format!("invalid char literal `{tok}` in const/lut"),
                ));
            }
        };
        return Ok(b as i64);
    }
    parse_i64(tok, line_no, "const value")
}

/// Splits a comma/whitespace-separated list while preserving `' '` / `','` / `'\''` char literals.
fn split_const_tokens(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] == b',' || bytes[i].is_ascii_whitespace()) {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        if bytes[i] == b'\'' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'\'' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            // Handle char range `'a'..'z'` as a single token!
            if i + 2 <= bytes.len() && &bytes[i..i + 2] == b".." {
                i += 2;
                if i < bytes.len() && bytes[i] == b'\'' {
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == b'\\' && i + 1 < bytes.len() {
                            i += 2;
                            continue;
                        }
                        if bytes[i] == b'\'' {
                            i += 1;
                            break;
                        }
                        i += 1;
                    }
                } else {
                    while i < bytes.len() && bytes[i] != b',' && !bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                }
            }
            out.push(body[start..i].to_string());
        } else {
            while i < bytes.len() && bytes[i] != b',' && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push(body[start..i].to_string());
        }
    }
    out
}

/// Parses 1-line byte-class LUT sugar:
///   `lut NAME = [',', '\n', '\r', '"']`
///   `lut NAME = [0..31, '"', '\\']`
///   `lut NAME = ~[' ', '\t', '\n', '\r']`
/// Compiles directly into a canonical 256-entry `ConstDef` (zero new IR variants!).
fn parse_lut_decl(line: &str, line_no: usize, module: &mut Module) -> Result<(), ParseError> {
    let rest = line
        .strip_prefix("lut")
        .ok_or_else(|| ParseError::new(line_no, "expected: lut <NAME> = [~][items...]"))?
        .trim();
    let (name_part, rhs_raw) = rest
        .split_once('=')
        .ok_or_else(|| ParseError::new(line_no, "expected: lut <NAME> = [items...]"))?;
    let name = name_part.trim();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return Err(ParseError::new(
            line_no,
            format!("invalid lut name `{name}`"),
        ));
    }
    let rhs = rhs_raw.trim();
    let (invert, bracketed) = if let Some(r) = rhs.strip_prefix('~') {
        (true, r.trim())
    } else {
        (false, rhs)
    };
    let inner = bracketed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| {
            ParseError::new(
                line_no,
                "lut expects: lut <NAME> = [a, b..c, ...] or ~[a, b..c, ...]",
            )
        })?;
    let mut table = vec![if invert { 1i64 } else { 0i64 }; 256];
    let set_val = if invert { 0i64 } else { 1i64 };
    for tok in split_const_tokens(inner) {
        if let Some((lo_s, hi_s)) = tok.split_once("..") {
            let lo = parse_const_atom(lo_s.trim(), line_no)?;
            let hi = parse_const_atom(hi_s.trim(), line_no)?;
            if !(0..=255).contains(&lo) || !(0..=255).contains(&hi) || lo > hi {
                return Err(ParseError::new(
                    line_no,
                    format!("lut byte range `{tok}` must be within 0..255 with lo <= hi"),
                ));
            }
            for b in lo..=hi {
                table[b as usize] = set_val;
            }
        } else {
            let v = parse_const_atom(&tok, line_no)?;
            if !(0..=255).contains(&v) {
                return Err(ParseError::new(
                    line_no,
                    format!("lut byte value `{tok}` out of range 0..255"),
                ));
            }
            table[v as usize] = set_val;
        }
    }
    module.consts.push(crate::ConstDef {
        name: name.to_string(),
        values: table,
    });
    Ok(())
}

fn parse_const_items(text: &str, vals: &mut Vec<i64>, line_no: usize) -> Result<bool, ParseError> {
    let (body, closed) = match text.rfind(']') {
        Some(pos) => {
            let tail = text[pos + 1..].trim();
            if !tail.is_empty() {
                return Err(ParseError::new(
                    line_no,
                    format!("unexpected trailing tokens after `]`: `{tail}`"),
                ));
            }
            (&text[..pos], true)
        }
        None => (text, false),
    };
    for tok in split_const_tokens(body) {
        vals.push(parse_const_atom(&tok, line_no)?);
    }
    Ok(closed)
}

fn is_inv_predicate_kw(tok: &str) -> bool {
    matches!(
        tok,
        "no_dangling"
            | "col_implies_no_rel"
            | "count_eq"
            | "reg_bound"
            | "count_bound"
            | "expr"
    )
}

fn parse_inv_kind(
    p: &[&str],
    reg_names: &std::collections::HashSet<String>,
    state: Option<&StateSchema>,
    line_no: usize,
) -> Result<InvKind, ParseError> {
    match p {
        ["no_dangling", rel, col_s, table] => Ok(InvKind::NoDangling {
            rel: (*rel).to_string(),
            col: parse_usize(col_s, line_no, "no_dangling col")?,
            table: (*table).to_string(),
        }),
        ["col_implies_no_rel", table, col_s, eq_s, rel, rel_col_s] => {
            let (col, col_name) = resolve_table_col(state, table, col_s, line_no)?;
            Ok(InvKind::ColImpliesNoRel {
                table: (*table).to_string(),
                col,
                col_name,
                eq_val: parse_i64(eq_s, line_no, "eq_val")?,
                rel: (*rel).to_string(),
                rel_col: parse_usize(rel_col_s, line_no, "rel_col")?,
            })
        }
        ["count_eq", kind, name, reg] => Ok(InvKind::CountEq {
            target: parse_count_target(kind, name, line_no)?,
            reg: (*reg).to_string(),
        }),
        ["reg_bound", reg, cmp_s, rhs_s] => {
            let cmp = parse_cmp(cmp_s, line_no)?;
            let rhs = if let Ok(v) = rhs_s.parse::<i64>() {
                RegRhs::Lit(v)
            } else {
                RegRhs::Reg((*rhs_s).to_string())
            };
            Ok(InvKind::RegBound {
                reg: (*reg).to_string(),
                cmp,
                rhs,
            })
        }
        ["count_bound", kind, name, cmp_s, bound_s] => Ok(InvKind::CountBound {
            target: parse_count_target(kind, name, line_no)?,
            cmp: parse_cmp(cmp_s, line_no)?,
            bound: parse_i64(bound_s, line_no, "count_bound")?,
        }),
        ["expr", rest @ ..] if !rest.is_empty() => {
            let expr_src = rest.join(" ");
            let mut env: HashMap<String, ValRef> = HashMap::new();
            let mut ops: Vec<TxOp> = Vec::new();
            for sub in expand_parens_lines(&expr_src, line_no)? {
                let (binding, op) =
                    parse_tx_op(&sub, &env, reg_names, state, &mut ops, 0, line_no)?;
                let slot = ValRef(ops.len() as u16);
                ops.push(op);
                if let Some(bname) = binding {
                    env.insert(bname, slot);
                }
            }
            if ops.is_empty() {
                return Err(ParseError::new(
                    line_no,
                    format!("empty `inv expr` predicate; {VALID_INV_FORMS}"),
                ));
            }
            Ok(InvKind::Expr { ops })
        }
        _ => Err(ParseError::new(
            line_no,
            format!(
                "invalid invariant predicate `{}`; {VALID_INV_FORMS}",
                p.join(" ")
            ),
        )),
    }
}

fn parse_count_target(kind: &str, name: &str, line_no: usize) -> Result<CountTarget, ParseError> {
    match kind {
        "tbl" => Ok(CountTarget::Table(name.to_string())),
        "rel" => Ok(CountTarget::Rel(name.to_string())),
        "queue" => Ok(CountTarget::Queue(name.to_string())),
        _ => Err(ParseError::new(
            line_no,
            format!("expected tbl|rel|queue, got `{kind}`"),
        )),
    }
}

fn parse_cmp(s: &str, line_no: usize) -> Result<CmpOp, ParseError> {
    match s {
        "==" | "eq" => Ok(CmpOp::Eq),
        "!=" | "ne" => Ok(CmpOp::Ne),
        "<" | "lt" => Ok(CmpOp::Lt),
        "<=" | "le" => Ok(CmpOp::Le),
        ">" | "gt" => Ok(CmpOp::Gt),
        ">=" | "ge" => Ok(CmpOp::Ge),
        _ => Err(ParseError::new(line_no, format!("unknown comparator `{s}`"))),
    }
}

fn parse_binop(s: &str) -> Option<BinOp> {
    Some(match s {
        "add" => BinOp::Add,
        "sub" => BinOp::Sub,
        "mul" => BinOp::Mul,
        "div" => BinOp::Div,
        "divz" => BinOp::Divz,
        "rem" => BinOp::Rem,
        "mod" => BinOp::Mod,
        "min" => BinOp::Min,
        "max" => BinOp::Max,
        "eq" => BinOp::Eq,
        "ne" => BinOp::Ne,
        "lt" => BinOp::Lt,
        "le" => BinOp::Le,
        "gt" => BinOp::Gt,
        "ge" => BinOp::Ge,
        "and" => BinOp::And,
        "or" => BinOp::Or,
        "xor" => BinOp::Xor,
        "shl" => BinOp::Shl,
        "shr" => BinOp::Shr,
        "ushr" => BinOp::Ushr,
        "ult" => BinOp::Ult,
        "ule" => BinOp::Ule,
        "ugt" => BinOp::Ugt,
        "uge" => BinOp::Uge,
        _ => return None,
    })
}

fn parse_unop(s: &str) -> Option<UnOp> {
    Some(match s {
        "neg" => UnOp::Neg,
        "abs" => UnOp::Abs,
        "not" => UnOp::Not,
        _ => return None,
    })
}

fn parse_arg(
    env: &HashMap<String, ValRef>,
    s: &str,
    line_no: usize,
) -> Result<Arg, ParseError> {
    if let Some(rest) = s.strip_prefix('@') {
        let idx: u16 = rest
            .parse()
            .map_err(|_| ParseError::new(line_no, format!("invalid ref `{s}`")))?;
        Ok(Arg::Ref(ValRef(idx)))
    } else if let Some(ch_res) = io_parser::parse_char_literal(s, line_no) {
        Ok(Arg::Lit(ch_res?))
    } else if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        let v = u64::from_str_radix(hex, 16)
            .map_err(|_| ParseError::new(line_no, format!("invalid hex literal `{s}`")))?;
        Ok(Arg::Lit(v as i64))
    } else if let Ok(v) = s.parse::<i64>() {
        Ok(Arg::Lit(v))
    } else if let Some(slot) = env.get(s) {
        Ok(Arg::Ref(*slot))
    } else {
        let mut names: Vec<&str> = env.keys().map(String::as_str).collect();
        names.sort_unstable();
        Err(ParseError::new(
            line_no,
            format!("unknown ref `{s}` (known bindings: {:?})", names),
        ))
    }
}

fn parse_usize(s: &str, line_no: usize, what: &str) -> Result<usize, ParseError> {
    s.parse::<usize>()
        .map_err(|_| ParseError::new(line_no, format!("invalid {what} `{s}`")))
}

fn parse_i64(s: &str, line_no: usize, what: &str) -> Result<i64, ParseError> {
    s.parse::<i64>()
        .map_err(|_| ParseError::new(line_no, format!("invalid {what} `{s}`")))
}

fn expect_arity(p: &[&str], expected: usize, line_no: usize) -> Result<(), ParseError> {
    if p.len() != expected {
        return Err(ParseError::new(
            line_no,
            format!(
                "`{}` expects {} operand(s), got {}",
                p[0],
                expected - 1,
                p.len() - 1
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_game_of_life_and_hashes_deterministically() {
        let src = r#"
fn life ([H,W]0..1) -> [H,W]0..1
win_sum2 3 3 @0
sub @1 @0
eq @2 3
eq @2 2
and @0 @4
or @3 @5
"#;
        let m1 = parse_module(src).unwrap();
        let m2 = parse_module(&format!("// comment\n{src}\nend\n")).unwrap();
        assert_eq!(m1.fns.len(), 1);
        assert_eq!(m1.fns[0].ops.len(), 6);
        assert_eq!(m1.content_hash(), m2.content_hash());
    }

    #[test]
    fn parses_irc_state_machine_and_invariants() {
        let src = r#"
state IRC
reg active 0..64 0
tbl clients cap 64 cols 1
rel members cap 256 arity 2

tx JOIN (cid:0..63, ch:0..7)
tbl_has clients @0
guard @2
rel_add members @0 @1

tx DROP (cid:0..63)
rel_del_where members 0 @0
tbl_del clients @0

inv no_ghosts no_dangling members 0 clients
inv authed_only col_implies_no_rel clients 0 0 members 0
"#;
        let m = parse_module(src).unwrap();
        assert!(m.state.is_some());
        assert_eq!(m.txs.len(), 2);
        assert_eq!(m.invs.len(), 2);
    }

    #[test]
    fn named_bindings_hash_identically_to_positional_refs() {
        let positional = r#"
fn life ([H,W]0..1) -> [H,W]0..1
win_sum2 3 3 @0
sub @1 @0
eq @2 3
eq @2 2
and @0 @4
or @3 @5
"#;
        let named = r#"
fn life (g:[H,W]0..1) -> [H,W]0..1
w = win_sum2 3 3 g
nb = sub w g
b3 = eq nb 3
b2 = eq nb 2
stay = and g b2
or b3 stay
"#;
        let m1 = parse_module(positional).unwrap();
        let m2 = parse_module(named).unwrap();
        assert_eq!(m1.content_hash(), m2.content_hash());
    }

    #[test]
    fn parenthesized_fn_and_tx_hash_identically_to_flat_ssa() {
        let flat = r#"
state S
reg cnt 0..16 0
tbl items cap 16 (status)

fn f (a:i64, b:i64) -> i64
t0 = mul a 3
t1 = sub b 1
add t0 t1

tx ADD (id:0..15)
h = tbl_has items id
nh = not h
guard nh
tbl_put items id 1
c = tbl_count items
reg_set cnt c
"#;
        let parens = r#"
state S
reg cnt 0..16 0
tbl items cap 16 (status)

fn f (a:i64, b:i64) -> i64
add (mul a 3) (sub b 1)

tx ADD (id:0..15)
guard (not (tbl_has items id))
tbl_put items id 1
reg_set cnt (tbl_count items)
"#;
        let m1 = parse_module(flat).unwrap();
        let m2 = parse_module(parens).unwrap();
        assert_eq!(m1.content_hash(), m2.content_hash());
    }

    #[test]
    fn infix_fn_and_tx_hash_identically_to_flat_ssa() {
        let flat = r#"
state S
reg score 0..1000 0
reg bonus 0..100 0

fn calc (a:0..100, b:0..100, c:0..100) -> 0..20000
t0 = mul b c
add a t0

tx ADD_SCORE (pts:1..50)
s = reg_get score
b = reg_get bonus
t0 = add s pts
t1 = add t0 b
g = le t1 1000
guard g
t2 = add s pts
t3 = add t2 b
reg_set score t3
"#;
        let infix = r#"
state S
reg score 0..1000 0
reg bonus 0..100 0

fn calc (a:0..100, b:0..100, c:0..100) -> 0..20000
a + b * c

tx ADD_SCORE (pts:1..50)
s = reg_get score
b = reg_get bonus
guard s + pts + b <= 1000
reg_set score (s + pts + b)
"#;
        let m1 = parse_module(flat).unwrap();
        let m2 = parse_module(infix).unwrap();
        assert_eq!(m1.content_hash(), m2.content_hash());
    }

    #[test]
    fn v019_tx_implicit_regs_compound_assign_and_inv_expr_hash_identically() {
        let verbose = r#"
state Escrow
reg st 0..2 0
reg bal 0..100 0
reg rel 0..100 0
reg tot 0..100 0

inv cons expr ((reg_get bal) + (reg_get rel)) == (reg_get tot)

tx DEPOSIT (amt:1..10)
g0 = eq (reg_get st) 0
guard g0
reg_set bal amt
reg_set tot (add (reg_get tot) amt)
reg_set st 1

tx RELEASE ()
g0 = eq (reg_get st) 1
guard g0
reg_set rel (add (reg_get rel) (reg_get bal))
reg_set bal 0
reg_set st 2
"#;
        let sugar = r#"
state Escrow
reg st 0..2 0
reg bal 0..100 0
reg rel 0..100 0
reg tot 0..100 0

inv cons expr bal + rel == tot

tx DEPOSIT (amt:1..10)
guard st == 0; bal = amt; tot += amt; st = 1

tx RELEASE ()
guard st == 1; rel += bal; bal = 0; st = 2
"#;
        let m1 = parse_module(verbose).unwrap();
        let m2 = parse_module(sugar).unwrap();
        assert_eq!(m1.content_hash(), m2.content_hash());
    }

    #[test]
    fn v022_tx_multi_token_unary_not_guard_hashes_identically() {
        let verbose = r#"
state IRC
tbl clients cap 16 cols 1
rel members cap 64 arity 2

tx CONNECT (cid:0..15)
h = tbl_has clients cid
nh = not h
guard nh
tbl_put clients cid 0

tx JOIN (cid:0..15, ch:0..7)
h = tbl_has clients cid
p = tbl_get clients cid 0
ok = eq p 1
g = and h ok
guard g
rel_add members cid ch
"#;
        let sugar = r#"
state IRC
tbl clients cap 16 cols 1
rel members cap 64 arity 2

tx CONNECT (cid:0..15)
guard !tbl_has clients cid
tbl_put clients cid 0

tx JOIN (cid:0..15, ch:0..7)
guard tbl_has clients cid && tbl_get clients cid 0 == 1
rel_add members cid ch
"#;
        let m1 = parse_module(verbose).unwrap();
        let m2 = parse_module(sugar).unwrap();
        assert_eq!(m1.content_hash(), m2.content_hash());
    }

    #[test]
    fn v029_tx_return_expr_hashes_identically() {
        let bare = r#"
state Room
reg bonus 0..100 5
tbl clients cap 16 cols 1
rel members cap 64 arity 2

tx CHECK_VAR (cid:0..15, ch:0..7)
r = rel_has members cid ch
emit 0 r
r

tx CHECK_REL (cid:0..15, ch:0..7)
rel_has members cid ch

tx SUM_INFIX (a:0..10, b:0..10)
a + b

tx SUM_REG (a:0..10)
a + bonus

tx ZERO ()
0
"#;
        let with_return = r#"
state Room
reg bonus 0..100 5
tbl clients cap 16 cols 1
rel members cap 64 arity 2

tx CHECK_VAR (cid:0..15, ch:0..7)
r = rel_has members cid ch
emit 0 r
return r

tx CHECK_REL (cid:0..15, ch:0..7)
return rel_has members cid ch

tx SUM_INFIX (a:0..10, b:0..10)
return (a + b)

tx SUM_REG (a:0..10)
return a + bonus

tx ZERO ()
return 0
"#;
        let m1 = parse_module(bare).unwrap();
        let m2 = parse_module(with_return).unwrap();
        assert_eq!(m1.content_hash(), m2.content_hash());

        // Bare `return` without an expression must report a clear parse error.
        let bad = "state S\ntx BAD ()\nreturn\n";
        let err = parse_module(bad).unwrap_err();
        assert!(err.message.contains("requires an expression"));
    }

    #[test]
    fn v036_anon_invariant_parses_identically() {
        let named = r#"
state Room
reg bal 0..100 0
reg cnt 0..16 0
tbl clients cap 16 cols 1
rel members cap 64 arity 2

inv inv_0 no_dangling members 0 clients
inv inv_1 reg_bound bal >= 0
inv inv_2 count_bound rel members <= 64
inv inv_3 col_implies_no_rel clients 0 0 members 0
inv inv_4 count_eq tbl clients cnt
inv inv_5 expr bal >= 0
inv my_custom no_dangling members 0 clients
"#;
        let anon = r#"
state Room
reg bal 0..100 0
reg cnt 0..16 0
tbl clients cap 16 cols 1
rel members cap 64 arity 2

inv no_dangling members 0 clients
inv reg_bound bal >= 0
inv count_bound rel members <= 64
inv col_implies_no_rel clients 0 0 members 0
inv count_eq tbl clients cnt
inv expr bal >= 0
inv my_custom no_dangling members 0 clients
"#;
        let m1 = parse_module(named).unwrap();
        let m2 = parse_module(anon).unwrap();
        assert_eq!(m1.invs.len(), 7);
        assert_eq!(m2.invs[0].name, "inv_0");
        assert_eq!(m2.invs[5].name, "inv_5");
        assert_eq!(m2.invs[6].name, "my_custom");
        assert_eq!(m1.content_hash(), m2.content_hash());
    }

    #[test]
    fn v040_named_columns_hash_identically_to_numeric_across_tx_inv_and_io() {
        let numeric = r#"
state Room
tbl clients cap 16 (authed, role)
tbl flags cap 16 (active)
rel members cap 64 arity 2

tx AUTH (cid:0..15)
guard tbl_has clients cid
r = tbl_get clients cid 1
tbl_put clients cid 1 r

tx PROMOTE (cid:0..15)
guard tbl_has clients cid
a = tbl_get clients cid 0
tbl_put clients cid a 2

tx ENABLE (cid:0..15)
tbl_put flags cid 1

tx JOIN (cid:0..15, ch:0..7)
guard tbl_has clients cid && tbl_get clients cid 0 == 1
rel_add members cid ch

inv authed_only col_implies_no_rel clients 0 0 members 0
inv check_role expr tbl_get clients 0 1 >= 0

io inspect (cid)
a = tbl_get clients cid 0
r = tbl_get clients cid 1
return a + r
end
"#;
        let named = r#"
state Room
tbl clients cap 16 (authed, role)
tbl flags cap 16 (active)
rel members cap 64 arity 2

tx AUTH (cid:0..15)
guard tbl_has clients cid
tbl_set clients cid authed 1

tx PROMOTE (cid:0..15)
guard tbl_has clients cid
tbl_put clients cid role 2

tx ENABLE (cid:0..15)
tbl_put flags cid active 1

tx JOIN (cid:0..15, ch:0..7)
guard tbl_has clients cid && tbl_get clients cid authed == 1
rel_add members cid ch

inv authed_only col_implies_no_rel clients authed 0 members 0
inv check_role expr tbl_get clients 0 role >= 0

io inspect (cid)
a = tbl_get clients cid authed
r = tbl_get clients cid role
return a + r
end
"#;
        let m_num = parse_module(numeric).unwrap();
        let m_nam = parse_module(named).unwrap();
        assert_eq!(m_num.content_hash(), m_nam.content_hash());

        // Also verify `tbl_set clients cid 0 1` matches `tbl_set clients cid authed 1`.
        let set_numeric = named.replace("tbl_set clients cid authed 1", "tbl_set clients cid 0 1");
        let m_set_num = parse_module(&set_numeric).unwrap();
        assert_eq!(m_num.content_hash(), m_set_num.content_hash());

        // Lossless `ultra pull` round-trip preserves exact BLAKE3 hash.
        let formatted = crate::format_module(&m_nam);
        let m_roundtrip = parse_module(&formatted).unwrap();
        assert_eq!(m_nam.content_hash(), m_roundtrip.content_hash());
    }

    #[test]
    fn v040_unknown_column_and_inv_errors_are_actionable() {
        let base = "state Room\ntbl clients cap 16 (authed, role)\nrel members cap 64 arity 2\n";

        for bad in [
            format!("{base}tx T (cid:0..15)\ntbl_get clients cid foo\n"),
            format!("{base}tx T (cid:0..15)\ntbl_set clients cid foo 1\n"),
            format!("{base}tx T (cid:0..15)\ntbl_put clients cid foo 1\n"),
            format!("{base}inv bad col_implies_no_rel clients foo 0 members 0\n"),
            format!("{base}io main ()\nx = tbl_get clients 0 foo\nreturn x\nend\n"),
        ] {
            let err = parse_module(&bad).unwrap_err();
            assert!(
                err.message.contains("unknown column 'foo' on table 'clients'"),
                "unexpected error: {}",
                err.message
            );
            assert!(
                err.message.contains("authed (0), role (1)"),
                "missing declared column list in error: {}",
                err.message
            );
        }

        let bad_inv = format!("{base}inv bad bogus_pred clients 0\n");
        let err = parse_module(&bad_inv).unwrap_err();
        assert!(err.message.contains("no_dangling"));
        assert!(err.message.contains("col_implies_no_rel"));
        assert!(err.message.contains("expr"));
    }

    #[test]
    fn v040_for_runs_desugars_bytes_and_slice_and_dedups_inverted_lut() {
        let src = r#"
lut WORD = ['a'..'z', 'A'..'Z', '0'..'9', '_']

io count_both (buf:bytes, ptr, len)
n = 0
for_runs p l in buf WORD
  if l == 1
    continue
  end
  n += 1
  if n > 100
    break
  end
end
for_runs p2 l2 in ptr len WORD
  n += l2
end
return n
end
"#;
        let m = parse_module(src).unwrap();
        assert_eq!(m.consts.len(), 2, "expected WORD + deduplicated __not_WORD");
        assert_eq!(m.consts[0].name, "WORD");
        assert_eq!(m.consts[1].name, "__not_WORD");
        assert_eq!(m.consts[1].values.len(), 256);
        for b in 0..256 {
            let expected = if m.consts[0].values[b] == 0 { 1 } else { 0 };
            assert_eq!(m.consts[1].values[b], expected, "mismatch at byte {b}");
        }

        // Lossless `ultra pull` round-trip preserves exact BLAKE3 hash.
        let formatted = crate::format_module(&m);
        let m2 = parse_module(&formatted).unwrap();
        assert_eq!(m.content_hash(), m2.content_hash());

        // Undefined LUT yields crisp actionable error listing available LUTs.
        let bad = r#"
lut WORD = ['a'..'z']
io f (buf:bytes)
for_runs p l in buf MISSING
  n = l
end
return 0
end
"#;
        let err = parse_module(bad).unwrap_err();
        assert!(err.message.contains("unknown LUT 'MISSING'"));
        assert!(err.message.contains("WORD"));
    }

    #[test]
    fn v047_bitwise_compound_assign_hashes_identically() {
        // 1. `tx` registers + `tx` locals: |=, &=, ^=, <<=, >>= must hash identically to explicit ops.
        let tx_explicit = r#"
state Bits
reg mask 0..65535 0

tx APPLY (a:0..255, s:0..7)
  tmp = a
  tmp = tmp | (a + 1)
  tmp = tmp & 255
  tmp = tmp ^ (a + 2)
  tmp = tmp << s
  tmp = tmp >> 1
  mask = mask | tmp
  mask = mask & (65535 - a)
  mask = mask ^ (a + 3)
  mask = mask << (s & 3)
  mask = mask >> 1
"#;
        let tx_sugar = r#"
state Bits
reg mask 0..65535 0

tx APPLY (a:0..255, s:0..7)
  tmp = a
  tmp |= a + 1
  tmp &= 255
  tmp ^= a + 2
  tmp <<= s
  tmp >>= 1
  mask |= tmp
  mask &= 65535 - a
  mask ^= a + 3
  mask <<= s & 3
  mask >>= 1
"#;
        let m_tx_exp = parse_module(tx_explicit).unwrap();
        let m_tx_sug = parse_module(tx_sugar).unwrap();
        assert_eq!(
            m_tx_exp.content_hash(),
            m_tx_sug.content_hash(),
            "tx bitwise/shift compound assignments must hash identically to explicit forms"
        );

        // 2. `io` local vars: |=, &=, ^=, <<=, >>= produce bit-identical hashes to explicit `set x (x op rhs)`.
        let io_explicit = r#"
io f (a, s)
  x = a
  set x x | 15
  set x x & 255
  set x x ^ a
  set x x << s
  set x x >> 1
  return x
end
"#;
        let io_sugar = r#"
io f (a, s)
  x = a
  x |= 15
  x &= 255
  x ^= a
  x <<= s
  x >>= 1
  return x
end
"#;
        let m_io_exp = parse_module(io_explicit).unwrap();
        let m_io_sug = parse_module(io_sugar).unwrap();
        assert_eq!(
            m_io_exp.content_hash(),
            m_io_sug.content_hash(),
            "io local bitwise/shift compound assignments must hash identically to explicit set forms"
        );

        // 3. `io` struct.field, bytes b[i], vec v[i], array a[i], and keyword-named vars inside match/blocks.
        let io_containers = r#"
struct Flags
  bits: i64
  tag: u8
end

io containers (p:Flags, b:bytes, v:vec, a:i64[], i, m)
  p.bits |= m + 1
  p.bits &= 65535
  p.bits ^= m
  p.bits <<= 2
  p.bits >>= 1
  p.tag |= 4
  b[i] |= 32
  b[i] &= 127
  b[i] ^= 1
  b[i] <<= 1
  b[i] >>= 1
  v[i] |= m
  v[i] &= 255
  v[i] ^= 7
  v[i] <<= 3
  v[i] >>= 2
  a[i] |= m
  a[i] &= 1023
  a[i] ^= 15
  a[i] <<= 4
  a[i] >>= 1
  match i
    0 =>
      if m != 0
        p.bits |= 1
      end
    _ =>
      p.bits ^= 2
  end
  return p.bits
end
"#;
        let m_cont = parse_module(io_containers).unwrap();
        let formatted = crate::format_module(&m_cont);
        let m_cont2 = parse_module(&formatted).unwrap();
        assert_eq!(
            m_cont.content_hash(),
            m_cont2.content_hash(),
            "container bitwise/shift compound assignments must round-trip losslessly"
        );
    }

    #[test]
    fn v049_test_blocks_parse_format_hash_and_std_isolation() {
        // 1. Module without tests keeps identical hash & omits `tests` in packed ULTR JSON.
        let base_src = r#"
fn add_two (a:i64, b:i64) -> i64
  add a b
end
"#;
        let base = parse_module(base_src).unwrap();
        assert!(base.tests.is_empty());
        let base_packed = crate::pack_module(&base).unwrap();
        let base_json = std::str::from_utf8(&base_packed[42..]).unwrap();
        assert!(
            !base_json.contains("\"tests\""),
            "empty tests must be omitted from ULTR payload for bit-identical backwards compat"
        );

        // 2. Module with `test` blocks + `assert`/`assert_eq`/`assert_ne` parses, formats, packs & roundtrips identically.
        let test_src = r#"
use std/math

fn add_two (a:i64, b:i64) -> i64
  add a b
end

test math_checks
  x = add_two 2 3
  assert_eq x 5
  assert_eq (add_two 10 20) 30
  assert_ne x 0
  assert (x == 5)
  b = bytes_new 8
  bytes_push b "ok" 2
  assert (str_eq (bytes_ptr b) (bytes_len b) "ok" 2)
end
"#;
        let (m1, _) = crate::load_module_bytes(test_src.as_bytes()).unwrap();
        assert_eq!(
            m1.tests.len(),
            1,
            "use std/math must not import stdlib tests into user module"
        );
        assert_eq!(m1.tests[0].name, "math_checks");
        assert_ne!(m1.content_hash(), base.content_hash());

        let formatted = crate::format_module(&m1);
        assert!(formatted.contains("test math_checks"));
        let (m2, _) = crate::load_module_bytes(formatted.as_bytes()).unwrap();
        assert_eq!(
            m1.content_hash(),
            m2.content_hash(),
            "format_module -> parse_module must roundtrip test blocks with identical hash"
        );

        let packed = crate::pack_module(&m1).unwrap();
        let (m3, is_bin) = crate::load_module_bytes(&packed).unwrap();
        assert!(is_bin);
        assert_eq!(m1, m3);
        assert_eq!(m1.content_hash(), m3.content_hash());

        // 3. Duplicate test names are rejected cleanly.
        let dup_src = "test a\n  assert 1\nend\ntest a\n  assert 1\nend\n";
        let err = parse_module(dup_src).unwrap_err();
        assert!(err.message.contains("duplicate test `a`"), "{err}");

        // 4. Parameters on test blocks are rejected cleanly.
        let bad_params = "test bad (x:i64)\n  assert x\nend\n";
        let err = parse_module(bad_params).unwrap_err();
        assert!(err.message.contains("cannot take parameters"), "{err}");
    }
}
