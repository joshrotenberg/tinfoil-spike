#!/bin/bash
set -euo pipefail
trap 'echo "Smoke test failed at line $LINENO" >&2' ERR
cd "$(dirname "$0")/.."
work=$(mktemp -d /tmp/tinfoil-smoke.XXXXXXXX)
trap 'rm -r "$work"' EXIT
cargo test --workspace --locked
cargo build --release --workspace --locked

# Build an independent Cargo project outside the packer's workspace.
mkdir -p "$work/examples/custom"
cp -R examples/custom/{Cargo.toml,Cargo.lock,src} "$work/examples/custom/"
ln -s "$PWD/crates" "$work/crates"
cargo build --release --locked --manifest-path "$work/examples/custom/Cargo.toml" --target-dir "$PWD/target"
(cd examples/demo && MIX_ENV=prod mix release --overwrite)
mkdir -p dist
tool="$PWD/target/release/tinfoil"
release=examples/demo/_build/prod/rel/demo
# The packer and both launchers are already built. Cargo and Mix can leave PATH.
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
"$tool" pack "$release" --entry Demo.CLI -o dist/demo
"$tool" pack "$release" --entry Demo.CLI -o dist/custom --launcher target/release/custom-launcher

if "$tool" pack "$release" --entry Demo.CLI --launcher "$tool" -o "$work/bad" 2>"$work/error"; then
  echo 'packer accepted itself as a launcher' >&2
  exit 1
fi
grep -q 'expected a v1 host' "$work/error"
[[ ! -e "$work/bad" ]]
# Check rejection of links in a throwaway copy, then change the same release in place.
cp -R "$release" "$work/demo"
ln -s bin/demo "$work/demo/link"
if "$tool" pack "$work/demo" --entry Demo.CLI -o "$work/linked" 2>"$work/error"; then
  echo 'packer accepted a symlink' >&2
  exit 1
fi
grep -q 'unsupported link' "$work/error"
unlink "$work/demo/link"
echo "same version, changed content" > "$work/demo/probe"
"$tool" pack "$work/demo" --entry Demo.CLI -o "$work/updated"
mv "$work/demo" "$work/release-input"
cp dist/demo dist/custom "$work"
cd "$work"
mkdir home
cache="$(pwd -P)/cache"
run() {
  env -i HOME="$PWD/home" TINFOIL_CACHE_DIR="$cache" PATH=/usr/bin:/bin:/usr/sbin:/sbin "$@"
}

for file in demo custom; do
  codesign --verify --strict "$file"
  "$tool" inspect "$file" > "$file.info"
  grep -qx 'release=demo' "$file.info"
  grep -qx 'entry=Demo.CLI' "$file.info"
  grep -Eq '^archive_bytes=[1-9][0-9]*$' "$file.info"
  grep -Eq '^sha256=[0-9a-f]{64}$' "$file.info"
done
digest=$(sed -n 's/^sha256=//p' demo.info)
grep -qx "sha256=$digest" custom.info
root="$cache/$digest"
"$tool" inspect updated > updated.info
updated=$(sed -n 's/^sha256=//p' updated.info)
[[ -n "$updated" && "$updated" != "$digest" ]]
cp demo resigned
codesign -f -s - -i tinfoil.resigned resigned
codesign --verify --strict resigned
"$tool" inspect resigned | cmp - demo.info
env -i HOME="$(pwd -P)/home" PATH="$PATH" ./resigned info > default.out
grep -Fxq "root=$(pwd -P)/home/Library/Caches/tinfoil-spike/$digest" default.out

# Neither an extracted release nor a BEAM process is needed for this command.
[[ $(run ./custom native) == native-only && ! -e "$cache" ]]
run ./demo info > stock.out & stock=$!
run ./custom info > custom.out & custom=$!
wait "$stock"
wait "$custom"
cmp stock.out custom.out
grep -Fxq "root=$root" stock.out
grep -Eq '^otp=[0-9]+$' stock.out
inode=$(stat -f %i "$root/bin/demo")

for file in ./demo ./custom; do
  run "$file" echo --transport stdio 'two words' '' --flag > argv.out
  printf 'arg=%s\n' --transport stdio 'two words' '' --flag | cmp - argv.out
  [[ $(printf 'from pipe\n' | run "$file" stdin) == 'from pipe' ]]
  status=0
  run "$file" exit 23 || status=$?
  [[ $status == 23 ]]
done
[[ $(run ./custom greet Ada) == 'arg=Hello, Ada!' ]]
[[ $(stat -f %i "$root/bin/demo") == "$inode" ]]
run ./updated info > updated.out
grep -Fxq "root=$cache/$updated" updated.out
[[ -f "$cache/$updated/probe" && ! -e "$root/probe" ]]

# Damage a copy of the compressed release. Never execute the modified Mach-O.
perl -0777 -pe 'my $i = rindex($_, "TFOIL001"); die "missing footer" if $i < 64;
  substr($_, $i - 64, 1) ^= "\x01"' demo > damaged
if "$tool" inspect damaged >/dev/null 2>&1; then
  echo 'inspect accepted corrupted payload' >&2
  exit 1
fi
echo "PASS: stock and custom launchers share $digest"
