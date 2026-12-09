#!/bin/bash
# Build the NIF against two libraries kept outside the assembled release.
set -euo pipefail
cd "$(dirname "$0")"
libs=${TINFOIL_FIXTURE_LIBS:-"$PWD/_build/external"}
mkdir -p "$libs"
export TINFOIL_FIXTURE_LIBS
TINFOIL_FIXTURE_LIBS=$(cd "$libs" && pwd -P)
leaf="$TINFOIL_FIXTURE_LIBS/libtinfoil_leaf.dylib"
bridge="$TINFOIL_FIXTURE_LIBS/libtinfoil_bridge.dylib"

# The NIF links the bridge by absolute path. The bridge needs this external run
# path to find its leaf. A repair must rewrite both imports and remove the rpath.
clang -dynamiclib -Wl,-headerpad_max_install_names -install_name "@rpath/${leaf##*/}" \
  native/dylibs/leaf.c -o "$leaf"
clang -dynamiclib -Wl,-headerpad_max_install_names -install_name "$bridge" \
  -Xlinker -rpath -Xlinker "$TINFOIL_FIXTURE_LIBS" native/dylibs/bridge.c "$leaf" -o "$bridge"

export MIX_ENV=prod
mix deps.get --only prod --check-locked
cargo fetch --locked --manifest-path native/rustler_demo/Cargo.toml
# A new external library directory must force Mix to invoke Cargo again.
mix compile --force
mix release --overwrite
