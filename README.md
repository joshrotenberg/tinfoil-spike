# Tinfoil bundling spike

[Read the product decision and technical spec](SPEC.md). This workspace tests one part of the proposed Tinfoil pivot. A packer takes a standard Elixir release and fits it into either a stock executable or a Rust program you wrote. You can replace the Elixir application without relinking the Rust program.

## Try the real hexpm-mcp server

Run these from the spike directory. The first two commands use the local Apple Silicon binary. The last one makes a read-only HTTPS request to Hex through the packaged MCP server.

```sh
./dist/hexpm_mcp --version
./scripts/check_hexpm.py ./dist/hexpm_mcp --transport stdio
mcp-repl -e 'call info {"name":"tinfoil"}' -- "$PWD/dist/hexpm_mcp"
```

To reproduce the build, run [scripts/hexpm.sh](scripts/hexpm.sh) on the tested Homebrew Apple Silicon toolchain. It takes a local repository path, exports tag `v0.3.10` into a temporary directory and uses the checkout's existing dependencies when available. Mix checks the tagged lockfile before assembling the release. The script uses Python 3 and the same Rust and Mix tools as the demo below. The test expects OTP 29 linked against Homebrew OpenSSL 4. It passes the installation prefix to `pack --allow`. The Rust packer handles relocation in a staging directory.

```sh
./scripts/hexpm.sh "$HOME/Code/github.com/joshrotenberg/hexpm-mcp"
# Include the live Hex request and inspect the running VM's loaded library paths.
HEXPM_LIVE=1 ./scripts/hexpm.sh "$HOME/Code/github.com/joshrotenberg/hexpm-mcp"
```

The stock launcher takes `--application hexpm_mcp` at pack time and requires `--transport stdio` at run time for this application. The [custom launcher](examples/hexpm/src/main.rs) in `dist/hexpm_mcp` also handles the standalone defaults, interrupts and installer path. [The integration findings](SPEC.md#hexpm-mcp-results) explain why. The test only plans a plugin install with `init --dry-run`. It never installs the plugin or changes a host configuration.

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

`native inspect` and `native verify` report the highest declared macOS deployment target and every file setting it. `pack` also checks the selected launcher and prints the result to stderr. Use the version of macOS you intend to support as a compatibility check.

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

## Try the small demo on Apple Silicon

Use a Mac with Rust (edition 2024), a C toolchain, Apple's `codesign`, Elixir 1.20 and OTP 29. The first build needs Cargo dependencies. Run from this directory.

```sh
./scripts/smoke.sh
./dist/demo echo --transport stdio 'two words'
./dist/custom native
./dist/custom greet Ada
./target/release/tinfoil inspect ./dist/custom
```

The smoke test builds the packer workspace, a separate custom Cargo project and the Mix fixture. It removes Cargo and Mix from PATH for packaging, then runs the executables in a temporary directory. It leaves the binaries in `dist/`. The manual examples use the default cache unless you export an absolute `TINFOIL_CACHE_DIR` first.

| Command | Who handles it | Expected output |
| --- | --- | --- |
| `./dist/demo echo hello` | Stock launcher hands off to Elixir | `arg=hello` |
| `./dist/custom native` | Rust alone | `native-only` |
| `./dist/custom greet Ada` | Rust builds a greeting and Elixir prints it | `arg=Hello, Ada!` |
| `./dist/custom info` | Elixir reports its runtime | Cache root and OTP version |
| `./dist/demo exit 23` | Elixir terminates the VM | No output, shell status 23 |

## Bring your own launcher

The [custom Cargo example](examples/custom) is an independent workspace. To use it elsewhere, copy it and update its path dependency to point to [the runtime crate](crates/runtime). Build a native executable and pass its path to `--launcher`. Declare `tinfoil_runtime::declare_launcher!();` at module scope and call `Bundle::current()?.command()?` when you need Elixir. The packer never runs the launcher during packaging.

```sh
cargo build --release --locked --manifest-path examples/custom/Cargo.toml --target-dir target
target/release/tinfoil pack examples/demo/_build/prod/rel/demo \
  --entry Demo.CLI --launcher target/release/custom-launcher -o dist/mine
./dist/mine greet Grace
```

Compare [the stock main](crates/launcher/src/main.rs) with [the custom main](examples/custom/src/main.rs). Both use [the same Elixir module](examples/demo/lib/demo.ex). The [packer](crates/cli/src/main.rs) can be used with another local release whose directory matches its name, includes ERTS and has a compatible CLI module. Use only trusted inputs. The output directory must exist. The packer can replace an existing Tinfoil bundle.

## Local results on 9 December 2026

macOS 27.2.1 arm64, Rust 1.100.1, Elixir 1.20.5, OTP 29. One representative run produced a 5,950,452-byte compressed archive. The signed executable was 6.72 MB with the stock launcher and 6.74 MB with the custom one. Both reported the same payload digest. A fresh release can contain different bytes, including a generated cookie.

| Invocation | Median elapsed time |
| --- | ---: |
| Custom native command without extraction | 3 ms |
| Stock info command with an empty extraction cache | 464 ms |
| Stock info command with an existing extraction cache | 227 ms |
| Custom greeting with an existing extraction cache | 283 ms |

Each row measures five local process launches after one untimed run, including process startup and exit. Cold means a new extraction directory on each launch. The OS file cache was left alone. The warm cases still start a new BEAM VM. These figures describe the tiny demo on one development machine.

Both binaries passed strict ad hoc signature verification and ran from an unrelated directory with an isolated home and only system directories on PATH. That does not establish clean-machine portability, notarization, or support for other OS and CPU combinations. The spike reads whole bundles into memory and assumes a trusted private cache. If the runtime reports a damaged cache entry, move the named digest directory aside and retry. See [the limits and next tests](SPEC.md#work-after-the-spike).

## Verification

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --manifest-path examples/custom/Cargo.toml -- --check
cargo clippy --manifest-path examples/custom/Cargo.toml --target-dir target --locked -- -D warnings
(cd examples/demo && mix format --check-formatted mix.exs 'lib/**/*.ex')
./scripts/smoke.sh
./scripts/native.sh
HEXPM_LIVE=1 ./scripts/hexpm.sh "$HOME/Code/github.com/joshrotenberg/hexpm-mcp"
./scripts/portable.sh dist
```
