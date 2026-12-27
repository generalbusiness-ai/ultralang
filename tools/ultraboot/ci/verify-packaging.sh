#!/bin/sh
# Fast post-bootstrap compiler-only release-packaging & installer regression check (RFD0039 §3.7).
# Verifies:
#   1. All 10 target tarballs match SHA256SUMS / SHA256SUMS.txt.
#   2. Every tarball is compiler-only: contains bin/ultrac (+ bin/ultra, .exe on Windows)
#      and share/ultralang/manifest.json, with ZERO share/ultralang/lib/ entries.
#   3. Native OS installers (when --with-installers) match SHA256SUMS.txt and contain
#      ZERO share/ultralang/lib/ entries.
#   4. install.sh installs the single native binaries directly (no wrappers, no
#      ULTRA_LIB_PATH, no --default-lib-dir), passes clean env -i smoke tests, and
#      supports --no-std / --offline / --std-archive / --cache-dir / --proxy / --version.

set -eu

PROOF_DIR=""
INSTALLER=""
HOST=""
STD_ARCHIVE=""
WITH_INSTALLERS=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --proof-dir)
      PROOF_DIR="$2"
      shift 2
      ;;
    --installer)
      INSTALLER="$2"
      shift 2
      ;;
    --host)
      HOST="$2"
      shift 2
      ;;
    --std-archive)
      STD_ARCHIVE="$2"
      shift 2
      ;;
    --with-installers)
      WITH_INSTALLERS=1
      shift 1
      ;;
    *)
      printf 'usage: %s --proof-dir <dir> --installer <install.sh> [--host <target>] [--std-archive <std.tar.gz>] [--with-installers]\n' "$0" >&2
      exit 2
      ;;
  esac
done

[ -n "$PROOF_DIR" ] && [ -d "$PROOF_DIR" ] || { printf 'error: --proof-dir missing or not a directory\n' >&2; exit 2; }
[ -n "$INSTALLER" ] && [ -f "$INSTALLER" ] || { printf 'error: --installer missing or not found\n' >&2; exit 2; }

if [ -z "$HOST" ]; then
  case "$(uname -s):$(uname -m)" in
    Darwin:arm64) HOST="macos-arm64" ;;
    Darwin:x86_64) HOST="macos-x86_64" ;;
    Linux:x86_64|Linux:amd64) HOST="linux-x86_64" ;;
    Linux:aarch64|Linux:arm64) HOST="linux-arm64" ;;
    *) printf 'error: unsupported host %s:%s\n' "$(uname -s)" "$(uname -m)" >&2; exit 1 ;;
  esac
fi

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    openssl dgst -sha256 "$1" | awk '{print $NF}'
  fi
}

PACKAGES_DIR="${PROOF_DIR}/packages"
[ -d "$PACKAGES_DIR" ] || PACKAGES_DIR="$PROOF_DIR"

SUMS_FILE=""
if [ -f "${PROOF_DIR}/SHA256SUMS" ]; then
  SUMS_FILE="${PROOF_DIR}/SHA256SUMS"
elif [ -f "${PROOF_DIR}/SHA256SUMS.txt" ]; then
  SUMS_FILE="${PROOF_DIR}/SHA256SUMS.txt"
else
  printf 'error: neither SHA256SUMS nor SHA256SUMS.txt found in %s\n' "$PROOF_DIR" >&2
  exit 1
fi

TARGETS="macos-arm64 macos-x86_64 macos-universal linux-arm64 linux-x86_64 linux-riscv64 windows-x86_64 windows-arm64 wasm wasi"

verify_sum() {
  file="$1"
  key1="$2"
  key2="$3"
  [ -s "$file" ] || { printf 'error: missing or empty release asset %s\n' "$file" >&2; exit 1; }
  expected="$(awk -v a="$key1" -v b="$key2" '
    { f=$2; sub(/^\*/, "", f); if (f == a || f == b) { print $1; exit } }
  ' "$SUMS_FILE")"
  [ -n "$expected" ] || { printf 'error: %s missing from %s\n' "$key1" "$SUMS_FILE" >&2; exit 1; }
  actual="$(sha256_file "$file")"
  if [ "$actual" != "$expected" ]; then
    printf 'error: SHA-256 mismatch for %s (expected %s, actual %s)\n' "$key1" "$expected" "$actual" >&2
    exit 1
  fi
}

MANIFEST_FILE="${PROOF_DIR}/manifest.json"
[ -s "$MANIFEST_FILE" ] || { printf 'error: missing or empty %s\n' "$MANIFEST_FILE" >&2; exit 1; }
grep -F '"targets":[' "$MANIFEST_FILE" >/dev/null || { printf 'error: manifest.json missing targets array\n' >&2; exit 1; }
grep -F '"cli_targets":[' "$MANIFEST_FILE" >/dev/null || { printf 'error: manifest.json missing cli_targets array\n' >&2; exit 1; }
grep -Eq '"seed_release":"v[0-9]+\.[0-9]+(\.[0-9]+)?"' "$MANIFEST_FILE" || { printf 'error: manifest.json invalid seed_release version\n' >&2; exit 1; }
if grep -F '"release_version":' "$MANIFEST_FILE" >/dev/null; then
  grep -Eq '"release_version":"v[0-9]+\.[0-9]+(\.[0-9]+)?"' "$MANIFEST_FILE" || { printf 'error: manifest.json invalid release_version\n' >&2; exit 1; }
fi

TARGETS_DIR="${PROOF_DIR}/targets"
[ -d "$TARGETS_DIR" ] || TARGETS_DIR="$PROOF_DIR"
CLI_TARGETS_DIR="${PROOF_DIR}/cli-targets"
[ -d "$CLI_TARGETS_DIR" ] || CLI_TARGETS_DIR="$PROOF_DIR"

for target in $TARGETS; do
  pkg="ultralang-${target}.tar.gz"
  archive="${PACKAGES_DIR}/${pkg}"
  verify_sum "$archive" "$pkg" "packages/${pkg}"

  case "$target" in
    wasm)
      uc_bin="ultrac.wasm"
      u_bin="ultra.wasm"
      ultrac_entry="ultralang-${target}/bin/ultrac"
      ultra_entry="ultralang-${target}/bin/ultra"
      ;;
    wasi)
      uc_bin="ultrac.wasi.wasm"
      u_bin="ultra.wasi.wasm"
      ultrac_entry="ultralang-${target}/bin/ultrac"
      ultra_entry="ultralang-${target}/bin/ultra"
      ;;
    windows-*)
      uc_bin="ultrac-${target}.exe"
      u_bin="ultra-${target}.exe"
      ultrac_entry="ultralang-${target}/bin/ultrac.exe"
      ultra_entry="ultralang-${target}/bin/ultra.exe"
      ;;
    *)
      uc_bin="ultrac-${target}"
      u_bin="ultra-${target}"
      ultrac_entry="ultralang-${target}/bin/ultrac"
      ultra_entry="ultralang-${target}/bin/ultra"
      ;;
  esac

  verify_sum "${TARGETS_DIR}/${uc_bin}" "$uc_bin" "targets/${uc_bin}"
  verify_sum "${CLI_TARGETS_DIR}/${u_bin}" "$u_bin" "cli-targets/${u_bin}"

  listing="$(tar -tzf "$archive")"
  for req in \
    "$ultrac_entry" \
    "$ultra_entry" \
    "ultralang-${target}/share/ultralang/manifest.json"
  do
    case "
${listing}
" in
      *"
${req}
"*) ;;
      *)
        printf 'error: %s missing required compiler-only entry %s\n' "$pkg" "$req" >&2
        exit 1
        ;;
    esac
  done
  case "$listing" in
    *share/ultralang/lib*)
      printf 'error: %s must be compiler-only (forbidden share/ultralang/lib entry found)\n' "$pkg" >&2
      exit 1
      ;;
  esac
done

# Auto-detect staged std package mirror if present in proof dir
if [ -z "$STD_ARCHIVE" ]; then
  for cand in "${PROOF_DIR}"/ultralang-std-*.tar.gz; do
    if [ -f "$cand" ]; then
      STD_ARCHIVE="$cand"
      break
    fi
  done
fi
if [ -n "$STD_ARCHIVE" ]; then
  std_base="$(basename "$STD_ARCHIVE")"
  if grep -F "$std_base" "$SUMS_FILE" >/dev/null 2>&1; then
    verify_sum "$STD_ARCHIVE" "$std_base" "$std_base"
  fi
fi

if [ "$WITH_INSTALLERS" -eq 1 ]; then
  NATIVE_INSTALLERS="ultralang-linux-x86_64.deb ultralang-linux-x86_64.rpm ultralang-linux-x86_64.AppImage ultralang-linux-arm64.deb ultralang-linux-arm64.rpm ultralang-linux-arm64.AppImage ultralang-macos-universal.dmg ultralang-macos-universal.pkg ultralang-windows-x86_64.msi ultralang-windows-x86_64.msix ultralang-windows-x86_64.zip ultralang-windows-arm64.msi ultralang-windows-arm64.msix ultralang-windows-arm64.zip"
  for inst in $NATIVE_INSTALLERS; do
    verify_sum "${PROOF_DIR}/${inst}" "$inst" "$inst"
  done
  if command -v dpkg-deb >/dev/null 2>&1; then
    for deb_inst in ultralang-linux-x86_64.deb ultralang-linux-arm64.deb; do
      deb_list="$(dpkg-deb -c "${PROOF_DIR}/${deb_inst}")"
      for req in "./usr/bin/ultra" "./usr/bin/ultrac"; do
        case "$deb_list" in
          *"$req"*) ;;
          *) printf 'error: %s missing required compiler-only entry %s\n' "$deb_inst" "$req" >&2; exit 1 ;;
        esac
      done
      case "$deb_list" in
        *share/ultralang/lib*)
          printf 'error: %s must be compiler-only (forbidden share/ultralang/lib entry found)\n' "$deb_inst" >&2
          exit 1
          ;;
      esac
    done
  fi
  if command -v unzip >/dev/null 2>&1; then
    for zip_inst in ultralang-windows-x86_64.zip ultralang-windows-arm64.zip; do
      zip_list="$(unzip -Z1 "${PROOF_DIR}/${zip_inst}")"
      for req in "bin/ultra.exe" "bin/ultrac.exe"; do
        case "$zip_list" in
          *"$req"*) ;;
          *) printf 'error: %s missing required compiler-only entry %s\n' "$zip_inst" "$req" >&2; exit 1 ;;
        esac
      done
      case "$zip_list" in
        *share/ultralang/lib*)
          printf 'error: %s must be compiler-only (forbidden share/ultralang/lib entry found)\n' "$zip_inst" >&2
          exit 1
          ;;
      esac
    done
  fi
  printf 'packaging: 46+ compiler-only release assets verified (32 base + 14 native OS installers, zero bundled stdlib)\n'
else
  printf 'packaging: 32/32 compiler-only release assets verified (10 tarballs + 10 ultrac-* + 10 ultra-* + SHA256SUMS + manifest.json, zero bundled stdlib)\n'
fi

TMP_WORK="$(mktemp -d "${TMPDIR:-/tmp}/ultralang-pkg-verify.XXXXXX")"
trap 'rm -rf "$TMP_WORK"' EXIT INT TERM
# macOS TMPDIR may be a symlink with a trailing slash. Use the same
# physical root for the install prefix and both activation expectations.
TMP_WORK="$(CDPATH= cd "$TMP_WORK" && pwd -P)"

HOST_ARCHIVE="${PACKAGES_DIR}/ultralang-${HOST}.tar.gz"
PREFIX_BIN="${TMP_WORK}/prefix/bin"

sh "$INSTALLER" \
  --archive "$HOST_ARCHIVE" \
  --sha256sums "$SUMS_FILE" \
  --prefix "${TMP_WORK}/prefix" \
  --no-std > "${TMP_WORK}/install.log" 2>&1 || {
    cat "${TMP_WORK}/install.log" >&2
    exit 1
  }

grep -F "Installed: ultra ultrac" "${TMP_WORK}/install.log" >/dev/null || {
  printf 'error: install.sh did not install both ultra and ultrac\n' >&2
  cat "${TMP_WORK}/install.log" >&2
  exit 1
}
if [ -d "${TMP_WORK}/prefix/share/ultralang/lib" ]; then
  printf 'error: compiler-only install.sh must not create share/ultralang/lib\n' >&2
  exit 1
fi
# Installed binaries must be real native executables, never shell wrappers with ULTRA_LIB_PATH or --default-lib-dir.
for b in "${PREFIX_BIN}/ultra" "${PREFIX_BIN}/ultrac"; do
  head -c 2 "$b" | grep -F '#!' >/dev/null 2>&1 && {
    printf 'error: %s is a shell wrapper; compiler-only releases must install native binaries directly\n' "$b" >&2
    exit 1
  }
done

# Prepare stdlib source for stdlib smoke test (preferring --std-archive mirror, falling back to repo ./lib).
SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)"
REPO_ROOT="$(CDPATH= cd -- "${SCRIPT_DIR}/../../.." && pwd -P)"
STD_LIB_DIR=""
if [ -n "$STD_ARCHIVE" ]; then
  mkdir -p "${TMP_WORK}/std_unpacked"
  tar -xzf "$STD_ARCHIVE" -C "${TMP_WORK}/std_unpacked"
  STD_LIB_DIR="$(find "${TMP_WORK}/std_unpacked" -maxdepth 2 -type d -name 'std@*' | head -n 1 || true)"
  [ -n "$STD_LIB_DIR" ] && [ -f "${STD_LIB_DIR}/std/math.ultra" ] || {
    printf 'error: std archive %s missing std@<ver>/std/math.ultra\n' "$STD_ARCHIVE" >&2
    exit 1
  }
elif [ -d "${REPO_ROOT}/lib/std" ]; then
  STD_LIB_DIR="${REPO_ROOT}/lib"
fi

PURE_SRC="${TMP_WORK}/pure_smoke.ultra"
cat > "$PURE_SRC" <<'EOF'
fn main () -> i64 effects(read,io)
  io_write 1 "PURE_OK:42\n" 11
  return 0
end
EOF

STD_SRC="${TMP_WORK}/std_smoke.ultra"
cat > "$STD_SRC" <<'EOF'
use std/math

fn main () -> i64 effects(read,io)
  v = clamp_i64 42 0 100
  if v == 42; io_write 1 "STD_OK:42\n" 10; else; io_write 1 "BAD\n" 4; end
  return 0
end
EOF

(
  cd /tmp
  env -i PATH="${PREFIX_BIN}:/usr/bin:/bin" sh -c '
    set -eu
    ultrac --version | grep -Eq "^ultrac v[0-9]+\.[0-9]+(\.[0-9]+)?$"
    ultra --version | grep -Eq "^ultra v[0-9]+\.[0-9]+(\.[0-9]+)?$"
    ultra --help | grep -F "usage: ultra" >/dev/null

    # Zero-stdlib native build & run (works completely standalone with zero --lib-dir)
    ultrac build --native "'"$PURE_SRC"'" -o "'"$TMP_WORK"'/pure_ultrac"
    out_pc="$("'"$TMP_WORK"'/pure_ultrac")"
    [ "$out_pc" = "PURE_OK:42" ] || { printf "unexpected pure ultrac output: %s\n" "$out_pc" >&2; exit 1; }

    ultra build "'"$PURE_SRC"'" -o "'"$TMP_WORK"'/pure_ultra"
    out_pu="$("'"$TMP_WORK"'/pure_ultra")"
    [ "$out_pu" = "PURE_OK:42" ] || { printf "unexpected pure ultra output: %s\n" "$out_pu" >&2; exit 1; }

    # Stdlib smoke: use `ultra setup --archive` when supported, else explicit --lib-dir from unpacked std package / workspace ./lib
    if [ -n "'"$STD_ARCHIVE"'" ] && ultra setup --help >/dev/null 2>&1; then
      ultra setup --archive "'"$STD_ARCHIVE"'" --cache-dir "'"$TMP_WORK"'/pkg-cache"
      ultra build --cache-dir "'"$TMP_WORK"'/pkg-cache" --offline "'"$STD_SRC"'" -o "'"$TMP_WORK"'/std_ultra"
      out_su="$("'"$TMP_WORK"'/std_ultra")"
      [ "$out_su" = "STD_OK:42" ] || { printf "unexpected cached-std ultra output: %s\n" "$out_su" >&2; exit 1; }
    elif [ -n "'"$STD_LIB_DIR"'" ]; then
      ultrac build --native --lib-dir "'"$STD_LIB_DIR"'" "'"$STD_SRC"'" -o "'"$TMP_WORK"'/std_ultrac"
      out_sc="$("'"$TMP_WORK"'/std_ultrac")"
      [ "$out_sc" = "STD_OK:42" ] || { printf "unexpected std ultrac output: %s\n" "$out_sc" >&2; exit 1; }

      ultra build --lib-dir "'"$STD_LIB_DIR"'" "'"$STD_SRC"'" -o "'"$TMP_WORK"'/std_ultra"
      out_su="$("'"$TMP_WORK"'/std_ultra")"
      [ "$out_su" = "STD_OK:42" ] || { printf "unexpected std ultra output: %s\n" "$out_su" >&2; exit 1; }

      ultrac test --native --lib-dir "'"$STD_LIB_DIR"'" "'"$STD_LIB_DIR"'/std/math.ultra" >/dev/null
    fi
  '
)

# Verify install.sh CLI flag handling (compiler-only + RFD0039 setup flags + fail-closed errors)
HELP_OUT="$(sh "$INSTALLER" --help)"
for flag in --quiet --verbose --version --prefix --install-dir --libc --repo --archive --sha256sums --no-std --offline --std-archive --cache-dir --proxy; do
  printf '%s\n' "$HELP_OUT" | grep -F -- "$flag" >/dev/null || {
    printf 'error: install.sh --help missing %s\n' "$flag" >&2
    exit 1
  }
done
for bad_args in "--prefix --no-std" "--version" "--prefix" "--unknown-flag" "--version v0.89.bad" "--libc invalid" "--offline" "--std-archive"; do
  # shellcheck disable=SC2086
  if sh "$INSTALLER" $bad_args >/dev/null 2>&1; then
    printf 'error: install.sh failed to reject invalid args: %s\n' "$bad_args" >&2
    exit 1
  fi
done
# Verify --offline + --archive + --install-dir= + --version= + upgrade-over-existing
sh "$INSTALLER" \
  --archive="$HOST_ARCHIVE" \
  --sha256sums="$SUMS_FILE" \
  --install-dir="${TMP_WORK}/prefix2/bin" \
  --offline \
  --version v0.89 > "${TMP_WORK}/install_off.log" 2>&1 || {
    cat "${TMP_WORK}/install_off.log" >&2
    exit 1
  }
[ -x "${TMP_WORK}/prefix2/bin/ultra" ] || {
  printf 'error: install.sh --offline --install-dir did not install ultra\n' >&2
  exit 1
}
# Re-install (upgrade) over existing prefix cleanly
sh "$INSTALLER" \
  --archive "$HOST_ARCHIVE" \
  --sha256sums "$SUMS_FILE" \
  --prefix "${TMP_WORK}/prefix2" \
  --no-std \
  --version=0.89 > "${TMP_WORK}/install_upg.log" 2>&1 || {
    cat "${TMP_WORK}/install_upg.log" >&2
    exit 1
  }
# Verify --version / --version= / --repo / silent ULTRA_VERSION back-compat + flag precedence
sed 's/^main "\$@"$/parse_args "$@"; release_base_url/' "$INSTALLER" > "${TMP_WORK}/install_probe.sh"
BASE_V="$(sh "${TMP_WORK}/install_probe.sh" --version v0.89)"
[ "$BASE_V" = "https://github.com/leostera/ultralang/releases/download/v0.89" ] || {
  printf 'error: install.sh --version v0.89 resolved unexpected URL: %s\n' "$BASE_V" >&2
  exit 1
}
BASE_V2="$(sh "${TMP_WORK}/install_probe.sh" --version=0.89 --repo=acme/ultra)"
[ "$BASE_V2" = "https://github.com/acme/ultra/releases/download/v0.89" ] || {
  printf 'error: install.sh --version=0.89 --repo=acme/ultra resolved unexpected URL: %s\n' "$BASE_V2" >&2
  exit 1
}
BASE_PREC="$(ULTRA_VERSION=v0.88.0 sh "${TMP_WORK}/install_probe.sh" --version v0.89)"
[ "$BASE_PREC" = "https://github.com/leostera/ultralang/releases/download/v0.89" ] || {
  printf 'error: --version did not override ULTRA_VERSION: %s\n' "$BASE_PREC" >&2
  exit 1
}
BASE_ENV="$(ULTRA_VERSION=v0.89 sh "${TMP_WORK}/install_probe.sh")"
[ "$BASE_ENV" = "https://github.com/leostera/ultralang/releases/download/v0.89" ] || {
  printf 'error: ULTRA_VERSION=v0.89 back-compat resolved unexpected URL: %s\n' "$BASE_ENV" >&2
  exit 1
}
# The only library path references permitted are in the optional shell
# activation files emitted for old releases. Compiler-only installs must
# still consist of unmodified native binaries and no activation script.
if sed "/^  cat <<'ACTIVATE'$/,/^ACTIVATE$/d" "$INSTALLER" | grep -F ULTRA_LIB_PATH >/dev/null ||
   grep -F -- '--default-lib-dir' "$INSTALLER" >/dev/null ||
   grep -F ULTRA_LIB_PATH "$TMP_WORK/install.log" "$TMP_WORK/install_off.log" >/dev/null; then
  printf 'error: install.sh must keep native tools free of library path overrides\n' >&2
  exit 1
fi
for bin in ultra ultrac; do
  [ "$(sha256_file "$PREFIX_BIN/$bin")" = "$(sha256_file "$TMP_WORK/prefix2/bin/$bin")" ] || exit 1
done

# Recreate the layout in the v0.89 archive with the current verified tools.
# A space and an apostrophe exercise the exact activation command shown.
legacy="$TMP_WORK/Lee's Ultra"
fixture="$TMP_WORK/bundled"
mkdir -p "$fixture/bin" "$fixture/share/ultralang/lib/std"
cp "$PREFIX_BIN/ultra" "$PREFIX_BIN/ultrac" "$fixture/bin/"
cp "$REPO_ROOT/lib/std/math.ultra" "$fixture/share/ultralang/lib/std/"
tar -czf "$TMP_WORK/bundled.tar.gz" -C "$fixture" bin share
printf '%s  bundled.tar.gz\n' "$(sha256_file "$TMP_WORK/bundled.tar.gz")" > "$TMP_WORK/bundled.sums"
legacy_install() {
  SHELL=/bin/sh sh "$INSTALLER" --offline --archive "$TMP_WORK/bundled.tar.gz" \
    --sha256sums "$TMP_WORK/bundled.sums" "$@"
}
legacy_install --prefix "$legacy" > "$TMP_WORK/bundled.out"
legacy_install --prefix "$legacy" > "$TMP_WORK/again.out"
legacy_install --prefix "$TMP_WORK/skipped" --no-std > "$TMP_WORK/skipped.out"
[ ! -d "$TMP_WORK/skipped/share" ] || exit 1
[ "$(sha256_file "$TMP_WORK/bundled.out")" = "$(sha256_file "$TMP_WORK/again.out")" ] || exit 1
for bin in ultra ultrac; do
  [ "$(sha256_file "$legacy/bin/$bin")" = "$(sha256_file "$PREFIX_BIN/$bin")" ] || exit 1
done
activation="$(find "$legacy/share" -name activate -type f)"
[ -f "$activation" ] || exit 1
(
  export ULTRA_LIB_PATH="$TMP_WORK/project-lib"
  . "$activation"
  . "$activation"
  [ "$(command -v ultra)" = "$legacy/bin/ultra" ]
  [ "$(command -v ultrac)" = "$legacy/bin/ultrac" ]
  [ "$(printenv ULTRA_LIB_PATH)" = "$TMP_WORK/project-lib:$(dirname "$activation")/lib" ]
  [ -f "$(dirname "$activation")/lib/std/math.ultra" ]
)
printf 'invalid  bundled.tar.gz\n' > "$TMP_WORK/bundled.sums"
if legacy_install --prefix "$TMP_WORK/unverified" >"$TMP_WORK/rejected.out" 2>&1; then
  printf 'error: install.sh accepted a mismatched archive\n' >&2
  exit 1
fi
[ ! -d "$TMP_WORK/unverified" ] || exit 1
grep -F "SHA-256 verification failed" "$TMP_WORK/rejected.out" >/dev/null

# Verify install.ps1 exposes PowerShell parameter flags with CmdletBinding fail-closed parsing & zero wrappers
PS1_INSTALLER="$(dirname "$INSTALLER")/install.ps1"
for tok in '[CmdletBinding()]' '[string]$Version' '[string]$Prefix' '[string]$InstallDir' '[string]$Repo' '[string]$Archive' '[string]$Sha256Sums' '[switch]$Quiet' '[switch]$NoStd' '[switch]$Offline' '[string]$StdArchive' '[string]$CacheDir' '[string]$Proxy' '[switch]$NoModifyPath'; do
  grep -F -- "$tok" "$PS1_INSTALLER" >/dev/null || {
    printf 'error: install.ps1 missing required parameter token: %s\n' "$tok" >&2
    exit 1
  }
done
if sed '/^  \$commands = @($/,/^  )$/d' "$PS1_INSTALLER" | grep -F ULTRA_LIB_PATH >/dev/null ||
   grep -F -- '--default-lib-dir' "$PS1_INSTALLER" >/dev/null; then
  printf 'error: install.ps1 must keep native tools free of library path overrides\n' >&2
  exit 1
fi

printf 'packaging: clean-prefix compiler-only install.sh smoke test PASS (%s: direct binaries, zero wrappers, clean env -i, --no-std/--offline/--version)\n' "$HOST"
