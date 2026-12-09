# Tinfoil as a standalone BEAM application bundler

**Product decision · 9 December 2026**

Pivot Tinfoil to a Rust CLI. Keep the existing Hex package and its releases available while the new tool proves it can ship an existing user's application. The first milestone is one ordinary Mix release packaged into two independently built Rust executables. [The local spike](README.md) exercises that milestone on Apple Silicon.

## What a user should be able to do

A developer with a working Elixir project installs Tinfoil, runs one command, and gets a file they can copy to another compatible machine. The recipient runs it without installing Erlang, Elixir, Tinfoil, or Rust. First use may unpack files into a private cache. Each platform needs its own executable, and the application may still require system libraries.

The proposed default workflow for a CLI is

```sh
tinfoil build --entry MyApp.CLI -o dist/myapp
./dist/myapp --help
```

Mix remains responsible for compiling Elixir, resolving the release and assembling its runtime. Tinfoil takes responsibility for turning that release into an executable, then distributing it. The stock path should require no Tinfoil dependency or Rust toolchain on the developer's machine. The CLI needs a compatible entry module. Projects that launch only through an OTP application callback may need a small adapter. A release with a single unambiguous entry can eventually take the shorter form `tinfoil build`.

A developer who wants control of the native program owns a normal Cargo project. The developer writes `main()`, chooses dependencies, and decides whether to start the BEAM at all. A terminal frontend might print completions locally, connect to a remote service, or start an embedded one. A command that needs Elixir should use the same runtime machinery as the stock launcher.

## Why keep Tinfoil

[Today's Tinfoil](https://github.com/joshrotenberg/tinfoil) already takes a tagged version through CI, checksums, provenance, GitHub Releases, installers, Homebrew and Scoop. Preserving that workflow gives existing users a reason to migrate. The [Burrito archive](https://github.com/burrito-elixir/burrito), [argument handling regression](https://github.com/burrito-elixir/burrito/issues/229) and [missing runtime builds](https://github.com/burrito-elixir/burrito/issues/240) make the packaging step the first thing to replace.

| Option | Consequence |
| --- | --- |
| **Pivot Tinfoil, retain the old release line** | One project can support the whole journey from build to install. Clearly label which documentation and versions apply to Mix and to the Rust CLI. |
| Keep an independent bundler and the current publisher | Useful if other tools want the bundler or migration stalls. Maintaining two configuration and release surfaces indefinitely would need a clear audience. |
| Archive Tinfoil alongside Burrito | Existing users lose a place to report distribution bugs before a replacement exists. The publishing features remain useful with other inputs. |

Use the standalone spike to evaluate the implementation without changing the live repository. Preserve the 0.2.x tags, Hex artifacts and pinned workflows. Publish the Rust tool separately from Hex, give its prereleases a distinct tag scheme, and keep a migration guide beside the old documentation. No automatic rewrites of `mix.exs` or release workflows.

**Migration gate.** Run a parallel, unpublished release of a real consumer such as `hexpm-mcp`. Compare executable behavior (especially `--transport stdio`), target names, release assets, checksums, attestations, installer behavior and upgrade paths against its current Tinfoil configuration. Exercise its existing release-please trigger and release attachment behavior. Switch defaults only after the maintainer can install, update and roll back that release. Then decide whether to freeze the Mix integration or keep it as a thin adapter. Keep the main project open through the transition.

## First spike

**Question.** Given an existing release and two precompiled launchers, can the packer produce two working, independently signed executables with the same payload and no Rust rebuild? Can user code decide when to hand off to Elixir?

The earlier `repol-spike` embedded a tar file with `include_bytes!`, started a daemon and ran a Rust REPL against it. That validated a native client with a BEAM core. This experiment moves bundling after linking, removes the daemon and fixed port, and exercises a synchronous CLI. Rebuilding an app should not force a rebuild of its launcher.

### Inputs and commands

Use a dependency-free Mix project with bundled ERTS and an explicit Elixir `main/1` entry. Build the packer and stock launcher once, and build the custom launcher in its own Cargo workspace. [The smoke test](scripts/smoke.sh) does this, assembles the release and runs these commands with only system tools on PATH.

```sh
release=examples/demo/_build/prod/rel/demo
tool=target/release/tinfoil
"$tool" pack "$release" --entry Demo.CLI -o dist/demo
"$tool" pack "$release" --entry Demo.CLI -o dist/custom \
  --launcher target/release/custom-launcher
"$tool" inspect dist/custom
```

`pack` expects an already assembled release. It locates the stock launcher next to the CLI unless given an explicit launcher path. `inspect` reports the release, entry module, compressed size and SHA-256 of the payload without executing the launcher. The future `build` command will orchestrate Mix and call the same packing code.

### Launcher contract

Both launchers call `declare_launcher!` at module scope. This emits a versioned Mach-O section so the packer can distinguish an opted-in launcher from another program that links the same library. The stock executable is the smallest example of the runtime API. A custom launcher can return before touching that API. When it needs Elixir it prepares a command, then chooses how to pass arguments, route I/O and manage the process.

```rust
use std::os::unix::process::CommandExt;
use tinfoil_runtime::Bundle;

tinfoil_runtime::declare_launcher!();

fn main() -> anyhow::Result<()> {
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "native") {
        println!("native-only");
        return Ok(());
    }
    let mut command = Bundle::current()?.command()?;
    Err(command.args(std::env::args_os().skip(1)).exec().into())
}
```

The [custom example](examples/custom/src/main.rs) also turns `greet Ada` into the Elixir arguments `echo` and `Hello, Ada!`. Both launchers inherit standard streams and use Unix `exec` for handoff. Rust can instead retain a child handle with `spawn`. Supervision and a bidirectional client protocol need separate tests.

The demo runs the release's `eval` command with a validated module name and a fixed call to `main(System.argv())`. User arguments remain separate OS arguments. The generated Mix script already inserts the argument separator. On the tested Mix version `start` dropped trailing arguments. `eval` uses a clean boot, so a CLI that needs an OTP application must explicitly start it. A later service mode should use the normal release startup path.

### Packaging and execution

1. Check the release's executable, bundled ERTS and launcher imports. [Resolve and stage native dependencies](#native-dependency-results) before archiving. Produce a sorted tar archive of regular files and directories, preserving executability, then compress it with Zstandard. Reject links and special files in this first implementation.
2. Work on a copy of the prebuilt launcher. Remove its old signature, check its format marker, attach the payload and update the Mach-O layout. Apply an ad hoc signature to the finished copy, verify it with `codesign --verify --strict`, check the payload and atomically rename it into place.
3. On a BEAM command, locate the payload in the current executable, validate lengths, digest and metadata, then look up the digest in the cache. The default root is `~/Library/Caches/tinfoil-spike`, overridable with `TINFOIL_CACHE_DIR`.
4. On a miss, unpack into a private sibling directory. Reject escaping paths, check the release executable, and publish the complete directory by rename. Concurrent launches may duplicate extraction work, but they must converge on one complete tree. A warm launch reuses it. Invalid existing entries fail closed.
5. Run the release with distribution disabled. No network fetch or external decompressor is needed at runtime.

The experimental wire format is specific to thin arm64 Mach-O executables. The packer grows the final `__LINKEDIT` segment. Zero padding before the body aligns the following code signature to 16 bytes. The reader uses `LC_CODE_SIGNATURE.dataoff` to find the end of the trailer.

```text
launcher | padding | body | SHA-256(body) | u64le(body length) | TFOIL001 | signature
body = UTF-8 release name + LF + UTF-8 entry + LF + tar.zst bytes
entry = module name (main/1) or otp:application_name (foreground application)
```

The digest covers the release and launch metadata. It excludes the native host so both launchers can reuse the same extracted tree. A checksum detects corruption. It provides no publisher identity. The spike trusts the local packager, launcher and cache owner, reads the bundle into memory, and does not rehash every extracted file on warm launch. A release may include a cookie or compiled configuration. Treat embedded files as public and supply secrets at runtime.

### Acceptance criteria

| Check | Passing result |
| --- | --- |
| Pack after linking | Build the custom launcher outside the packer workspace. Pack both without Cargo on PATH. Verify both signatures, then ad hoc re-sign, inspect and run a copy. |
| Move the file | Copy only the executables to an unrelated directory with isolated HOME and system-only PATH. Both report an OTP root inside the extracted cache. |
| Bring your own Rust | `custom native` succeeds with no cache. `custom greet Ada` prints `arg=Hello, Ada!` from the Elixir fixture. |
| Preserve CLI behavior | Both preserve flags, whitespace, empty arguments, piped input and exit status 23. |
| Share the payload | Both report the same digest, simultaneous cold starts succeed and a warm start reuses the same extracted executable. |
| Fail safely | Reject the packer itself as a launcher. A corrupted body fails inspection. Unit and integration tests reject invalid lengths, unsafe metadata, links and incomplete cache entries. |

**Result on Apple Silicon — proceed to a real CLI.** The two executables shared a payload digest, a native command skipped extraction, and changing release contents under the same version selected a new cache directory. A second ad hoc signature preserved the bundle. [Local measurements and reproduction steps](README.md#local-results-on-9-december-2026) cover the development host only.

**Revisit the format** if Developer ID signing or notarization invalidates the payload, or production launchers need a custom linker. Keep the launch API independent of the on-disk representation so a platform can use a different container.

## hexpm-mcp results

**Second spike · 9 December 2026.** The released [hexpm-mcp v0.3.10](https://github.com/joshrotenberg/hexpm-mcp/tree/v0.3.10) at `48fe80e` ran from one 11.89 MB file on Apple Silicon. The build used its existing plain Mix release with Elixir 1.20.5 and OTP 29. The Elixir sources, application configuration and lockfile stayed unchanged. The staged release required native library relocation and an environment hook. Burrito remains a dependency of this tag. Its wrapper and runtime download service were never invoked.

### What broke

| Observed failure | Resolution in this spike | Where it belongs |
| --- | --- | --- |
| The first executable failed even on `--version` with `UndefinedFunctionError` for `HexpmMcp.CLI.main/1`. | Added `pack --application hexpm_mcp`. The release runs `Application.ensure_all_started(:hexpm_mcp, :permanent)` via `eval`, then waits with `Process.sleep(:infinity)`. | Shared runtime option for applications that own VM shutdown. It starts the requested dependency tree, without promising full OTP release boot semantics. |
| Plain Mix startup defaults to HTTP. The standalone installer could not find the outer executable. | The [Rust launcher](examples/hexpm/src/main.rs) supplies the stdio default and passes its own path to `init --binary` unless explicitly supplied. It clears inherited Burrito markers so Cheer reads `System.argv()`. | Application-specific behavior. A future upstream integration could consume a documented launcher path directly. |
| The first Ctrl-C printed the Erlang BREAK menu to stdout and waited for another interrupt. | The launcher supplies `+B` so one SIGINT terminates the process by signal without corrupting stdout. SIGTERM and stdin EOF exit 0. | A choice for this protocol frontend. Leave other hosts free to choose their signal behavior. |
| `crypto.so` referenced Homebrew OpenSSL. After relocating libcrypto alone, a live request still loaded a Homebrew provider and another copy of libcrypto. | [The OpenSSL recipe](crates/native/src/openssl.rs) adds the legacy provider, license and config to the Rust packer's dependency plan and sets the release environment. The shared repair code relocates both binaries. | Target-specific packaging. Checking link metadata alone misses runtime-loaded plugins. |

### Evidence and remaining risks

[The integration test](scripts/hexpm.sh) built stock and custom executables with identical payload digests. It tested the stock path with explicit stdio and the custom path with no arguments, explicit stdio and short flags. With isolated HOME and system-only PATH, [the client probe](scripts/check_hexpm.py) negotiated MCP 2025-11-25, checked all 24 tool names, exercised a tool validation error and a successful prompt, and verified stream cleanliness through shutdown. A SIGTERM notice stayed on stderr. CLI checks covered help, version, exit 2 on invalid transport and the outer executable path in an installation dry run.

With `HEXPM_LIVE=1`, a successful `info` lookup for Tinfoil triggered TLS. The running process mapped `beam.smp`, `crypto.so`, `libcrypto.4.dylib` and `legacy.dylib` from the extraction cache. The test checks for duplicate copies and Homebrew-loaded shared libraries. A separate `mcp-repl` session repeated the lookup after moving and renaming the executable into a path with spaces.

This establishes a working local stdio server on one development Mac. A clean Mac without Homebrew, Developer ID signing and notarization, other OpenSSL layouts, HTTP serving, and actual plugin installation remain untested. The shared OTP mode relies on the application to terminate the VM. Plain Mix releases that expect all release applications to start or rely on a specific boot order need a separate test.

## Native dependency results

**Third spike · 9 December 2026.** Keep dependency discovery in [`tinfoil-native`](crates/native/src/lib.rs). The same code handled OTP's crypto NIF, Exqlite and Rustler. Only OpenSSL needed extra knowledge about files loaded at runtime. The application-specific relocation script has been removed.

| Release | Inspection on macOS arm64 | Runtime evidence |
| --- | --- | --- |
| [hexpm-mcp 0.3.10](scripts/hexpm.sh) | 24 Mach-O images including two external binaries. Four edits covered `crypto.so`, `otp_test_engine.so`, `libcrypto.4.dylib` and `legacy.dylib`. | Stock and custom packaging produced identical payloads. A live Hex request loaded one copy of each OpenSSL binary from the cache. Removing the provider failed verification. |
| [Exqlite 0.43.0](examples/exqlite) | The C NIF compiled with bundled SQLite. Its only import was `libSystem`. Its absolute install name was its own ID, so the plan normalized one ID and copied zero libraries. | An in-memory database returned two rows totaling 42. |
| [Rustler 0.38.0](examples/rustler) | The NIF imported a bridge by absolute path. The bridge used `@rpath` to import a second test library. The packer copied two libraries, edited all three images and removed the bridge's build-time search path. | Removing the leaf made source inspection fail. The packaged NIF returned 42 with both originals hidden. The test restored them afterward. |

[The NIF tests](scripts/native.sh) run renamed executables with a fresh cache, isolated home and system-only PATH. They rescan the extracted payloads. The Rustler case also checks the actual load commands with `otool`. The libraries in this fixture are deliberately small so the result depends on both calls.

### Packaging rules

1. Inspect regular files by magic and read arm64 load commands without executing input. Distinguish `LC_ID_DYLIB` from imports. Leave absolute system imports under `/usr/lib/` and `/System/Library/` alone. Follow other imports recursively, resolving absolute paths, `@loader_path` and unambiguous `@rpath` references against the importer's own run paths.
2. Preserve the release layout. Place external libraries in `native/` by canonical basename. Reject collisions, missing libraries, and sources outside explicit `--allow` roots before copying. A custom launcher cannot rely on extracted files for its own load-time imports.
3. Apply edits only to a staged copy. Convert non-system imports to direct `@loader_path` references, normalize absolute IDs, remove run paths, ad hoc sign edited images and verify their signatures. Rescan the tree before publishing the repaired directory or archiving it. The stock and custom builds can consume the same repaired tree.
4. For the supported Homebrew layout, require a matching legacy provider beside libcrypto and a license at the installation prefix. Include a minimal default configuration. Set `OPENSSL_MODULES` and default `OPENSSL_CONF` in the staged release's `env.sh`. These variables also reach child processes. The recipe recognizes versioned 3 and 4 libraries. Only OpenSSL 4 was exercised.

### Limits

The scanner cannot infer arbitrary runtime loads or data files. Removing run paths may affect plugins loaded later. Add a targeted runtime test for any such library. The current implementation rejects embedded OpenSSL layouts it cannot verify, external frameworks, unresolved weak imports, inherited-only run paths and `@executable_path`. It inspects only the arm64 slice of universal binaries and refuses to edit those binaries. Thin them before repair. An image also needs enough header space for the new load commands. Verification checks dependencies and recipe files, without certifying the provenance, redistribution rights or runtime behavior of third-party libraries.

## macOS deployment targets

Read the arm64 slice of every release image and every external image in the copy plan. Use `LC_BUILD_VERSION.minos` for macOS or the older `LC_VERSION_MIN_MACOSX.version`. Ignore the SDK version. Compare major, minor and patch components numerically. For a bundle, include the actual launcher in that calculation. Report all ties, including libraries discovered indirectly. A non-macOS-only image fails inspection.

The maximum is a conservative lower bound for running the whole set of files. An optional helper can raise it even if the main program never invokes that helper. A missing declaration makes compatibility uncertain. `native verify --min-macos VERSION` and `pack --min-macos VERSION` require every image to declare a compatible target. The packer checks this before publishing an executable. Neither the Mach-O deployment targets nor the bundle format change.

On the development Mac, the launcher alone declared 11.0. The hexpm-mcp payload required 27.0 because of ERTS and OpenSSL. Exqlite and Rustler both required 27.2, set by `sqlite3_nif.so` and the two external fixture libraries respectively. The [workflow](.github/workflows/macos-portability.yml) builds its own artifacts on macOS 26 and checks the actual versions against an explicit 26.0 baseline. The fixture build sets `MACOSX_DEPLOYMENT_TARGET` to match. ERTS and OpenSSL come from Homebrew bottles and keep their original targets. The [runtime job](scripts/portable.sh) then exercises those artifacts on a separate runner with Homebrew access blocked.

## Work after the spike

1. **Verify portability.** Repeat the hexpm-mcp live test on a clean Mac without Homebrew. Exercise target-specific shared libraries, runtime configuration and NIFs on that machine. Validate signed downloads under quarantine before promising macOS distribution.
2. **Make the default path convenient.** Ship the packer with a matching prebuilt launcher. Add `build`, release selection and optional project configuration. Keep `pack` as the low-level entry for existing CI pipelines. Define compatibility checks, bounded extraction, cache ownership, cleanup and a signing policy before using untrusted artifacts.
3. **Add targets one at a time.** Build on matching native CI runners, beginning with Linux x86-64. Verify the ERTS, ABI and native libraries on each target. Treat Windows process behavior, PE signing, ELF packaging and macOS notarization as separate engineering tasks. Defer hosted ERTS downloads and cross-compilation.
4. **Move distribution behind the CLI.** Reuse Tinfoil's existing workflow and installer behavior as the acceptance suite. Keep packaging local by default and require an explicit publishing action. Apply the migration gate above.

Standalone `.exs` scripts, `Mix.install`, other BEAM build tools, remote clients and a generic daemon protocol are future experiments. None is required to validate the first release workflow.
