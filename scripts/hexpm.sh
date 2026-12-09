#!/bin/bash
# Add the Elixir entry point to a temporary export of the tagged application.
set -euo pipefail
cd "$(dirname "$0")/.."
repo=${1:-"$HOME/Code/github.com/joshrotenberg/hexpm-mcp"}
repo=$(cd "$repo" && pwd -P)
here=$PWD
work=$(mktemp -d /tmp/tinfoil-hexpm.XXXXXXXX)
trap 'rm -r "$work"' EXIT
python=$(command -v python3)
mkdir -p dist "$work/src" "$work/run/home"
cargo build --workspace --locked --release
tool="$here/target/release/tinfoil"
platform=$(uname -s)
flags=()
allow=()
if [[ $platform == Darwin ]]; then
  flags=(--min-macos "${TINFOIL_MIN_MACOS:-$(sw_vers -productVersion)}")
  allow=(--allow "${TINFOIL_OPENSSL_PREFIX:-$(brew --prefix openssl@4)}")
fi
commit=48fe80e58903beadc8ee28913080d2783b01de99
[[ $(git -C "$repo" rev-parse 'v0.3.10^{commit}') == "$commit" ]] || {
  echo 'Unexpected hexpm-mcp v0.3.10 commit' >&2
  exit 1
}
git -C "$repo" archive "$commit" | tar -x -C "$work/src"
cp examples/hexpm/entry.ex "$work/src/lib/hexpm_tinfoil_cli.ex"
(
  cd "$work/src"
  unset BURRITO_TARGET SNODO_PATH CHEER_PATH TINFOIL_PATH MIX_BUILD_PATH MIX_DEPS_PATH
  export MIX_ENV=prod
  if [[ -d "$repo/deps" ]]; then
    cp -R "$repo/deps" .
  fi
  mix deps.get --only prod --check-locked
  # The runtime job consumes this build output on both platforms.
  "$here/scripts/build-fixture.sh" "$tool" "$here/dist/hexpm_mcp" \
    --no-deps-get --entry HexpmTinfoil.CLI "${flags[@]}"
  # Assemble a second release to exercise the lower-level commands below.
  mix release --overwrite
)
rel="$work/src/_build/prod/rel/hexpm_mcp"
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
"$tool" native inspect "$rel" > "$work/plan"
if [[ $platform == Darwin ]]; then
  grep -q 'include legacy provider' "$work/plan"
  if "$tool" native repair "$rel" -o "$work/disallowed" 2>"$work/refusal"; then
    echo "unexpectedly bundled external files without permission" >&2
    exit 1
  fi
  grep -q 'outside allowed roots' "$work/refusal"
  [[ ! -e "$work/disallowed" ]]
fi
# Exercise both standalone repair and pack's automatic staging on the original.
fixed="$work/hexpm_mcp"
"$tool" native repair "$rel" "${allow[@]}" -o "$fixed"
"$tool" native verify "$fixed" "${flags[@]}"
# With no entry option, Tinfoil starts the OTP app named after the release.
"$tool" pack "$fixed" "${flags[@]}" -o "$work/run/otp"
"$tool" pack "$fixed" --entry HexpmTinfoil.CLI "${flags[@]}" -o "$work/run/staged"
"$tool" pack "$rel" --entry HexpmTinfoil.CLI "${allow[@]}" "${flags[@]}" -o "$work/run/direct"
"$tool" native inspect "$rel" | cmp - "$work/plan"
if [[ $platform == Darwin ]]; then
  mv "$fixed/native/legacy.dylib" "$work/removed-provider"
  if "$tool" native verify "$fixed" >"$work/provider-log" 2>&1; then
    echo 'missing provider went undetected' >&2
    exit 1
  fi
  grep -q 'missing bundled OpenSSL legacy provider' "$work/provider-log"
fi
cp dist/hexpm_mcp "$work/run/"
cd "$work/run"
for file in otp staged direct hexpm_mcp; do
  if [[ $platform == Darwin ]]; then codesign --verify --strict "$file"; fi
  "$tool" inspect "$file" > "$file.info"
done
grep -Fxq 'entry=otp:hexpm_mcp' otp.info
grep -Fxq 'entry=HexpmTinfoil.CLI' hexpm_mcp.info
cmp staged.info direct.info
cat hexpm_mcp.info
# Fail closed if an accidental HTTP fallback is selected in this test.
isolated() {
  env -i PATH="$PATH" HOME="$PWD/home" TINFOIL_CACHE_DIR="$PWD/cache" HEXPM_MCP_PORT=-1 "$@"
}
probe() { isolated "$python" "$here/scripts/check_hexpm.py" "$@"; }
probe ./otp --transport stdio
isolated HEXPM_SHUTDOWN=SIGINT "$python" "$here/scripts/check_hexpm.py" ./otp --transport stdio
probe ./hexpm_mcp
probe ./hexpm_mcp --transport stdio
probe ./hexpm_mcp -- -t
for sig in SIGTERM SIGINT; do
  isolated HEXPM_SHUTDOWN="$sig" "$python" "$here/scripts/check_hexpm.py" ./hexpm_mcp -t stdio
done
[[ $(isolated ./hexpm_mcp --version) == 'hexpm_mcp 0.3.10' ]]
isolated ./hexpm_mcp --help > help.out
grep -q -- '--transport' help.out
status=0
isolated ./hexpm_mcp --transport bogus > usage.out 2>&1 || status=$?
[[ $status == 2 ]]
# Dry run only. No host command runs and no user settings are touched.
isolated ./hexpm_mcp init --dry-run --host codex --codex-bin /usr/bin/true --output json > plan.out
"$python" - <<'PY'
from pathlib import Path
import json
plan = json.loads(Path("plan.out").read_text())
assert plan["status"] == "planned" and not Path(plan["install_dir"]).exists()
assert Path(plan["binary"]["source"]).samefile("hexpm_mcp")
PY
# Explicit CLI choices take precedence over the standalone defaults.
isolated ./hexpm_mcp init --binary "$PWD/otp" --dry-run --host codex --codex-bin /usr/bin/true --output json > override.out
"$python" -c 'import json, pathlib; assert pathlib.Path(json.load(open("override.out"))["binary"]["source"]).samefile("otp")'
if [[ ${HEXPM_LIVE:-0} == 1 ]]; then
  isolated HEXPM_LIVE=1 "$python" "$here/scripts/check_hexpm.py" ./hexpm_mcp
fi
echo "PASS hexpm-mcp CLI, OTP startup, stock launcher, init dry run and stdio"
