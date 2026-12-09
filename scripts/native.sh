#!/bin/bash
# Exercise a self-contained C NIF, followed by a Rust NIF with two external dylibs.
set -euo pipefail
trap 'echo "Native fixture failed at line $LINENO" >&2' ERR
cd "$(dirname "$0")/.."
work=$(mktemp -d /tmp/tinfoil-native.XXXXXXXX)
libs="$(pwd -P)/examples/rustler/_build/external"
cleanup() {
  local name
  for name in libtinfoil_{bridge,leaf}.dylib; do
    if [[ -f "$work/$name" ]]; then mv "$work/$name" "$libs/$name"; fi
  done
  rm -r "$work"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
mkdir -p dist "$work/run/home"
cargo build --workspace --release --locked
tool="$PWD/target/release/tinfoil"
out="$PWD/dist"
min_macos=${TINFOIL_MIN_MACOS:-$(sw_vers -productVersion)}
export MIX_ENV=prod
unset MIX_BUILD_PATH MIX_DEPS_PATH EXQLITE_USE_SYSTEM EXQLITE_SYSTEM_CFLAGS EXQLITE_SYSTEM_LDFLAGS

run_bundle() {
  local name=$1 expected=$2 cache="$work/cache $1"
  codesign --verify --strict "dist/$name"
  cp "dist/$name" "$work/run/renamed $name"
  (
    cd "$work/run"
    env -i HOME="$PWD/home" PATH=/usr/bin:/bin:/usr/sbin:/sbin TINFOIL_CACHE_DIR="$cache" \
      "./renamed $name" > "$name.out"
    grep -Fx "$expected" "$name.out"
  )
  local digest
  digest=$("$tool" inspect "dist/$name" | sed -n 's/^sha256=//p')
  [[ $digest =~ ^[0-9a-f]{64}$ ]]
  extracted="$cache/$digest"
  [[ -d "$extracted" ]]
  "$tool" native verify "$extracted" --min-macos "$min_macos"
}

(cd examples/exqlite && mix deps.get --only prod --check-locked && mix release --overwrite)
sql=examples/exqlite/_build/prod/rel/exqlite_demo
"$tool" native inspect "$sql" > "$work/sql-plan"
grep 'sqlite3_nif.so' "$work/sql-plan"
grep -F ', 0 external binaries,' "$work/sql-plan"
grep -E '^Minimum macOS: [0-9]+\.[0-9]+' "$work/sql-plan"
# Every supported arm64 release is newer than 10.15. Reject the claim before publishing.
if "$tool" pack "$sql" --entry ExqliteDemo.CLI --min-macos 10.15 -o "$work/too-old" 2>"$work/version-error"; then
  echo 'packer accepted an incompatible deployment target' >&2
  exit 1
fi
grep -Fq 'exceeds requested macOS 10.15' "$work/version-error"
[[ ! -e "$work/too-old" ]]
(cd examples/exqlite && "$tool" build --no-deps-get --min-macos "$min_macos" -o "$out/exqlite_demo")
run_bundle exqlite_demo 'exqlite rows=2 sum=42'

TINFOIL_FIXTURE_LIBS="$libs" examples/rustler/build.sh
rust=examples/rustler/_build/prod/rel/rustler_demo
"$tool" native inspect "$rust" > "$work/rust-plan"
grep -F ', 2 external binaries,' "$work/rust-plan"
grep '^copy .*libtinfoil_' "$work/rust-plan"
grep -F "rewrite $libs/libtinfoil_bridge.dylib -> @loader_path/" "$work/rust-plan"
grep -F 'rewrite @rpath/libtinfoil_leaf.dylib -> @loader_path/libtinfoil_leaf.dylib' "$work/rust-plan"
grep -Fx "  remove rpath $libs" "$work/rust-plan"
(cd examples/rustler && TINFOIL_FIXTURE_LIBS="$libs" "$tool" build --no-deps-get --allow "$libs" \
    --min-macos "$min_macos" -o "$out/rustler_demo")
"$tool" native inspect "$rust" > "$work/rust-plan-after"
cmp "$work/rust-plan" "$work/rust-plan-after"
# The input release must still require both originals. The bundle must need neither.
mv "$libs/libtinfoil_leaf.dylib" "$work/"
if "$tool" native inspect "$rust" >"$work/missing" 2>&1; then
  echo 'scanner accepted a missing transitive dylib' >&2
  exit 1
fi
grep -q 'libtinfoil_leaf.dylib' "$work/missing"
echo 'PASS: missing transitive library rejected'
mv "$libs/libtinfoil_bridge.dylib" "$work/"
run_bundle rustler_demo 'rustler=42'
bridge="$extracted/native/libtinfoil_bridge.dylib"
otool -L "$bridge" > "$work/bridge-imports"
grep -F '@loader_path/libtinfoil_leaf.dylib (' "$work/bridge-imports"
otool -l "$bridge" > "$work/bridge-commands"
if grep -q 'cmd LC_RPATH' "$work/bridge-commands"; then
  echo 'bundled bridge retains a build-time rpath' >&2
  exit 1
fi
for file in "$bridge" "$extracted/native/libtinfoil_leaf.dylib"; do
  codesign --verify --strict "$file"
done
echo 'PASS: Exqlite and Rustler with a two-hop dependency chain'
