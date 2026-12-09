# Tinfoil bundling spike

Tinfoil builds a single runnable executable from a BEAM project. The first supported toolchain is **Elixir with Mix** on Apple Silicon and x86-64 Linux (glibc). The executable includes ERTS and unpacks into a private cache on first use. [Design and limits](SPEC.md)

## Quick start

Run this in the directory containing your application's `mix.exs`.

```sh
tinfoil build
./dist/my_app
```

Replace `my_app` with the release name printed by the command. Copy the executable to a compatible machine running the same OS and architecture. Build separately on each target.

To try the spike from source, use Rust (edition 2024), Elixir 1.20 and OTP 29. Install the Xcode command line tools on macOS or `build-essential`, `binutils` and `patchelf` on Ubuntu 24.04. Build the tool once from this repository and keep the stock launcher beside it.

```sh
cargo build --release --locked --workspace
export PATH="$PWD/target/release:$PATH"
cd examples/demo
tinfoil build
./dist/demo echo hello
tinfoil inspect dist/demo
```

## How build works

Tinfoil sets `MIX_ENV=prod`, fetches production dependencies, asks Mix to assemble a fresh release in a temporary directory and packages it as `dist/<release>`. An existing lockfile must be current. Mix may create one on first use. `--no-deps-get` skips fetching. The project keeps its usual Mix build cache. The command runs project code during compilation, so build only trusted projects.

Mix chooses the release using the project's default. Use `--release NAME` when several are defined without a default. For startup, explicit flags take precedence. Otherwise the Mix adapter checks these in order.

1. An Elixir escript's configured `main_module`. It starts the configured app first, unless `app: nil` is set.
2. An OTP application with a startup callback in the project or its included umbrella children. It must own VM shutdown.
3. A single Elixir module exporting `main/1` in the project's own compiled code.

If several entries match, the build asks you to choose. Dependencies are excluded from automatic selection. A library with no runnable entry needs a CLI module or startup callback.

```sh
tinfoil build --release api --application my_api
tinfoil build --entry MyApp.CLI -o dist/my-tool
tinfoil build --allow /absolute/path/to/vendor/lib
```

`--entry` directly calls `Module.main/1` without starting the app. `--application` starts an OTP app and its dependencies. Inside Elixir, `System.argv()` returns the arguments and `System.fetch_env!("TINFOIL_BIN_PATH")` returns the outer executable path. Build creates output directories and refuses to replace unrelated files.

Already have an assembled release? `tinfoil pack _build/prod/rel/my_app -o dist/my_app` skips Mix entirely. It expects an existing output directory and defaults to the OTP application named after the release.

## Wrap a long-running service

Assemble a release with bundled ERTS, then select its foreground launcher when packing.

```sh
tinfoil pack --service mix _build/prod/rel/my_app -o dist/my_app
tinfoil pack --service relx _build/prod/rel/my_server \
  --allow "$(brew --prefix openssl@4)" -o dist/my_server
```

The bundle runs Mix's `start` or Relx's `foreground`. Enable `extended_start_script` in Relx and use a production release with copied files. Pass runtime settings through the environment and run the executable in the foreground under your service manager. Relx retains its node naming and distribution settings. For several instances of one bundle, point `RELX_OUT_FILE_PATH` at a separate writable directory per instance if Relx renders config templates.

Run `./scripts/service.sh` with Mix, Rebar3 and OTP linked to Homebrew OpenSSL 4 to assemble and test both examples. The Erlang example serves HTTPS on loopback with a temporary test certificate. The test blocks access to Homebrew at runtime, verifies the certificate and response, and checks that the loaded OpenSSL library and legacy provider came from the bundle.

[macOS CI](.github/workflows/macos-portability.yml) assembles the service bundles in its build job and runs the same probes from the downloaded artifacts in a fresh runtime job.

For OpenSSL, native repair appends to Mix's `env.sh` or inserts exports after the root directory is set in the stock extended Relx launchers. It checks the launcher layout before editing. The `--allow` option is needed for `pack` when it copies OpenSSL from that installation.

## Try the real hexpm-mcp server

Build the test server from a local clone of [hexpm-mcp](https://github.com/joshrotenberg/hexpm-mcp) with tag `v0.3.10` available. The last command below makes a live read-only request to Hex.

```sh
./scripts/hexpm.sh "$HOME/Code/github.com/joshrotenberg/hexpm-mcp"
./dist/hexpm_mcp --version
./scripts/check_hexpm.py ./dist/hexpm_mcp --transport stdio
mcp-repl -e 'call info {"name":"tinfoil"}' -- "$PWD/dist/hexpm_mcp"
```

[The build script](scripts/hexpm.sh) verifies the tag, exports a temporary source tree and adds [one Elixir entry module](examples/hexpm/entry.ex) to that copy. Version 0.3.10 normally selects stdio and finds the installer path through Burrito. The module supplies these defaults through ordinary arguments. The original checkout, Mix configuration and lockfile stay untouched. The script also exercises the default OTP entry with explicit `--transport stdio`.

The test uses Python 3 and OTP 29. On macOS, the build includes OTP’s Homebrew OpenSSL 4 dependency. The lower-level repair tests supply the installation prefix explicitly. On Ubuntu the application uses the system OpenSSL 3 library. Use `HEXPM_LIVE=1` to include the live lookup and inspect loaded libraries. Installer checks use `init --dry-run` and leave host configuration alone.

## Inspect and repair native dependencies

[The native crate](crates/native/src/lib.rs) runs inside `build` and `pack` on both platforms. It examines the assembled release, including ERTS, executables and NIFs. It stages a copy if a file needs editing. A launcher must link only to system libraries because it starts before the payload is available.

Run the two [NIF fixtures](scripts/native.sh) with Hex and the build tools from the quick start installed. The first run fetches locked dependencies. The script leaves both the original releases and the bundled executables available for inspection.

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

`native inspect` prints the source paths, copies and edits without executing the release. Review them before passing one or more `--allow` directories. For `pack` and `native repair`, only external files under those canonical paths can be copied. `build` also recognizes three specific files from the active Apple Silicon Homebrew OpenSSL installation when OTP’s crypto NIF imports that library. It reports automatic inclusion of libcrypto, its matching legacy provider and license. Other libraries and custom prefixes still need `--allow`. To study a repaired release separately, use a new destination with the original release name.

```sh
stage=$(mktemp -d)
"$tool" native repair "$rel" --allow "$libs" -o "$stage/rustler_demo"
"$tool" native verify "$stage/rustler_demo"
```

`native verify` rescans an unpacked tree for remaining repairs and checks any bundled Homebrew OpenSSL runtime files. `tinfoil inspect <executable>` checks the bundle digest and displays metadata. Neither command exercises application code. See [native dependency results](SPEC.md#native-dependency-results) for the runtime tests and macOS restrictions.

## Linux portability

[Linux CI](.github/workflows/linux-portability.yml) builds all three executables on x86-64 Ubuntu 24.04. A second job downloads only the binaries and probes, then runs them as an unprivileged user in a fresh Ubuntu 24.04 container. It has no Erlang, Elixir, Rust or Tinfoil installation. Python drives the test. A live Hex request checks TLS and the process’s loaded libraries.

Linux bundles use the host’s glibc and standard shared libraries, including OpenSSL 3 for the Hex server. A compatible runtime also needs the usual Unix shell utilities and CA certificates for HTTPS. The cache defaults to `$XDG_CACHE_HOME/tinfoil-spike` or `~/.cache/tinfoil-spike`. Set `TINFOIL_CACHE_DIR` to choose a different location on an executable filesystem.

Use `tinfoil build --strip-debug` or `tinfoil pack RELEASE --strip-debug -o FILE` to reduce Linux bundle size. This runs GNU `strip --strip-debug` on the staged `erts-*/bin/beam.smp` before compression. It skips runtimes that already lack debug sections. The original release, application code and NIFs retain their debug information. Omit the flag if you need native source locations when debugging the bundled VM.

For private libraries, give each importing binary a RUNPATH to its direct dependencies at build time and pass the corresponding `--allow` directories. Tinfoil uses `patchelf` on a staged copy to replace build paths with paths relative to the importing file. [ELF details and limitations](SPEC.md#linux-x86-64)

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

Run the last command in the clean runtime environment on Linux or on a Mac with Homebrew installed.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
mix format --check-formatted crates/cli/src/build/assemble.exs examples/hexpm/entry.ex
(cd examples/demo && mix format --check-formatted mix.exs 'lib/**/*.ex')
./scripts/smoke.sh
./scripts/build.sh
./scripts/native.sh
HEXPM_LIVE=1 ./scripts/hexpm.sh "$HOME/Code/github.com/joshrotenberg/hexpm-mcp"
./scripts/portable.sh dist
```
