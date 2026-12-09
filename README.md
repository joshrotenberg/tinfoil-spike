# Tinfoil bundling spike

Tinfoil turns an ERTS-inclusive Mix release into a single executable for Apple Silicon. The executable unpacks into a private cache on first use. Every bundle uses the same [stock launcher](crates/launcher/src/main.rs). Application behavior stays in Elixir. [Read the design and limits](SPEC.md).

## Quick start

Use a Mac with Rust (edition 2024), Xcode command line tools, Elixir 1.20 and OTP 29. From the repository root, build the packer and launcher once, then package the demo.

```sh
cargo build --release --locked --workspace
(cd examples/demo && MIX_ENV=prod mix release --overwrite)
mkdir -p dist
target/release/tinfoil pack examples/demo/_build/prod/rel/demo --entry Demo.CLI -o dist/demo
./dist/demo echo hello
target/release/tinfoil inspect dist/demo
```

For an OTP app that owns its shutdown, omit `--entry`. Tinfoil starts the application named after the release. If they differ, use `--application NAME`. For a command that should exit when its Elixir function returns, use `--entry Module` to call `Module.main/1`.

```sh
target/release/tinfoil pack _build/prod/rel/my_app -o dist/my_app
```

Keep `tinfoil-launcher` beside `tinfoil` on the build machine. Only the resulting executable goes to the user. Inside the application, `System.argv()` returns the arguments and `System.fetch_env!("TINFOIL_BIN_PATH")` returns the outer executable path. Use trusted inputs and an existing output directory. The packer can replace an existing Tinfoil bundle.

## Try the real hexpm-mcp server

Build the test server from a local clone of [hexpm-mcp](https://github.com/joshrotenberg/hexpm-mcp) with tag `v0.3.10` available. The last command below makes a live read-only request to Hex.

```sh
./scripts/hexpm.sh "$HOME/Code/github.com/joshrotenberg/hexpm-mcp"
./dist/hexpm_mcp --version
./scripts/check_hexpm.py ./dist/hexpm_mcp --transport stdio
mcp-repl -e 'call info {"name":"tinfoil"}' -- "$PWD/dist/hexpm_mcp"
```

[The build script](scripts/hexpm.sh) verifies the tag, exports a temporary source tree and adds [one Elixir entry module](examples/hexpm/entry.ex) to that copy. Version 0.3.10 normally selects stdio and finds the installer path through Burrito. The module supplies these defaults through ordinary arguments. The original checkout, Mix configuration and lockfile stay untouched. The script also exercises the default OTP entry with explicit `--transport stdio`.

The test uses Python 3 and OTP 29 linked to Homebrew OpenSSL 4. The Rust packer handles relocation using the allowed installation prefix. Use `HEXPM_LIVE=1` to include the live lookup and inspect loaded libraries. Installer checks use `init --dry-run` and leave host configuration alone.

## Inspect and repair native dependencies

[The native crate](crates/native/src/lib.rs) runs inside `pack` on Apple Silicon. It examines the assembled release, including ERTS, executables and NIFs. It stages a copy if a file needs editing. A launcher must link only to system libraries because it starts before the payload is available.

Run the two [NIF fixtures](scripts/native.sh) with Rust, Elixir, Hex, make and the Xcode command line tools installed. The first run fetches locked dependencies. The script leaves both the original releases and the signed bundles available for inspection.

```sh
./scripts/native.sh
./dist/exqlite_demo    # exqlite rows=2 sum=42
./dist/rustler_demo    # rustler=42
tool=./target/release/tinfoil
rel=examples/rustler/_build/prod/rel/rustler_demo
libs=examples/rustler/_build/external
"$tool" native inspect "$rel"
"$tool" pack "$rel" --allow "$libs" --entry RustlerDemo.CLI -o dist/rustler_demo
```

`native inspect` prints the source paths, copies and edits without executing the release. Review them before passing one or more `--allow` directories. Only external files under those canonical paths can be copied. To study a repaired release separately, use a new destination with the original release name.

```sh
stage=$(mktemp -d)
"$tool" native repair "$rel" --allow "$libs" -o "$stage/rustler_demo"
"$tool" native verify "$stage/rustler_demo"
```

`native verify` rescans an unpacked tree for remaining repairs and checks the OpenSSL runtime files. `tinfoil inspect <executable>` checks the bundle digest and displays metadata. Neither command exercises application code. See [native dependency results](SPEC.md#native-dependency-results) for the runtime tests and macOS restrictions.

## Check the minimum macOS version

`native inspect` and `native verify` report the highest declared macOS deployment target and every file setting it. `pack` also checks the stock launcher and prints the result to stderr. Use the version of macOS you intend to support as a compatibility check.

```sh
tool=./target/release/tinfoil
rel=examples/exqlite/_build/prod/rel/exqlite_demo
"$tool" native inspect "$rel"
"$tool" pack "$rel" --entry ExqliteDemo.CLI --min-macos "$(sw_vers -productVersion)" -o dist/exqlite_demo
```

For example, `--min-macos 15.0` rejects a NIF built for 27.2. The check also fails if an image has no deployment target. Without the flag, Tinfoil reports missing declarations alongside the highest known version. This option cannot lower the requirement of precompiled code. See [how the minimum is calculated](SPEC.md#macos-deployment-targets).

## Test without Homebrew access

[The two-job workflow](.github/workflows/macos-portability.yml) builds all three applications on a macOS 26 arm64 runner and requires a deployment target of 26.0 or earlier. The second job downloads a tar archive containing only the three signed binaries and the two runtime probes. It has no source checkout or build step. The local equivalent after building the fixtures and server is

```sh
./scripts/portable.sh dist
```

[The runtime probe](scripts/portable.sh) first proves that a readable Homebrew executable becomes unreadable under the sandbox. Each application starts with a fresh home and cache, a system-only PATH and reads denied under `/opt/homebrew` and `/usr/local`. The probe checks code signatures, runs both NIFs and makes a live HTTPS request to Hex. The Python observer checks the server's library mappings from outside the sandbox. A network outage fails the live test.

The runner still has development tools installed. This tests dependency isolation on an ordinary GitHub-hosted Mac. It does not exercise Gatekeeper, notarization or a pristine OS install. The probe fails if the deprecated `sandbox-exec` utility is unavailable or its denial check stops working.

## Local results on 9 December 2026

On macOS 27.2.1 arm64, Rust 1.100.1, Elixir 1.20.5 and OTP 29 the demo was about 6.7 MB. The [smoke test](scripts/smoke.sh) checks arguments, exit status, piped input, concurrent cold starts, warm cache reuse and damaged bundles. A warm start still launches a new BEAM VM.

The spike reads whole bundles into memory and assumes a trusted private cache. If the runtime reports a damaged cache entry, move the named digest directory aside and retry. See [the limits and next tests](SPEC.md#work-after-the-spike).

## Verification

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
mix format --check-formatted examples/hexpm/entry.ex
(cd examples/demo && mix format --check-formatted mix.exs 'lib/**/*.ex')
./scripts/smoke.sh
./scripts/native.sh
HEXPM_LIVE=1 ./scripts/hexpm.sh "$HOME/Code/github.com/joshrotenberg/hexpm-mcp"
./scripts/portable.sh dist
```
