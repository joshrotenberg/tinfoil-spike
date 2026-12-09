use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use tinfoil_native::{MacOsVersion, Plan};
use tinfoil_runtime::Bundle;

#[derive(Parser)]
#[command(about = "Pack a local Mix release for Apple Silicon")]
struct Cli {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Inspect or stage native dependencies in an unpacked release.
    Native {
        #[command(subcommand)]
        action: Native,
    },
    /// Combine an ERTS-inclusive release with a prebuilt launcher.
    Pack {
        release: PathBuf,
        /// Elixir module implementing main/1.
        #[arg(
            long,
            required_unless_present = "application",
            conflicts_with = "application"
        )]
        entry: Option<String>,
        /// Start this OTP application with its dependencies and wait for it to exit the VM.
        #[arg(long, required_unless_present = "entry")]
        application: Option<String>,
        /// Permit bundling libraries and recipe files under this directory. Repeatable.
        #[arg(long)]
        allow: Vec<PathBuf>,
        /// A native executable using tinfoil-runtime. Defaults to the sibling tinfoil-launcher.
        #[arg(long)]
        launcher: Option<PathBuf>,
        /// Reject a launcher or payload that cannot declare support for this macOS version.
        #[arg(long, value_name = "VERSION")]
        min_macos: Option<MacOsVersion>,
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Verify the embedded digest and print metadata without running the file.
    Inspect { file: PathBuf },
}

#[derive(Subcommand)]
enum Native {
    /// Show dependencies and planned edits without running or changing the release.
    Inspect { release: PathBuf },
    /// Produce a repaired copy in a new directory.
    Repair {
        release: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long)]
        allow: Vec<PathBuf>,
    },
    /// Fail on unresolved libraries or remaining host paths.
    Verify {
        release: PathBuf,
        /// Require every image to declare a deployment target at or below this version.
        #[arg(long, value_name = "VERSION")]
        min_macos: Option<MacOsVersion>,
    },
}

fn main() -> Result<()> {
    match Cli::parse().action {
        Action::Native { action } => match action {
            Native::Inspect { release } => println!("{}", Plan::inspect(&release)?),
            Native::Repair {
                release,
                output,
                allow,
            } => {
                let plan = Plan::inspect(&release)?;
                plan.repair(&output, &allow)?;
                println!("{}\nVerified {}", plan, output.display());
            }
            Native::Verify { release, min_macos } => {
                let plan = Plan::inspect(&release)?;
                plan.verify_clean()?;
                let target = plan.deployment_target();
                if let Some(requested) = min_macos {
                    target.require_compatible(requested)?;
                }
                println!("{target}");
                println!("Verified {}", release.display());
            }
        },
        Action::Pack {
            allow,
            release,
            entry,
            application,
            launcher,
            min_macos,
            output,
        } => {
            let host = match launcher {
                Some(path) => path,
                None => std::env::current_exe()?.with_file_name("tinfoil-launcher"),
            };
            let entry = match application {
                Some(app) => format!("otp:{app}"),
                None => {
                    let module = entry.context("missing entry module")?;
                    ensure!(
                        !module.starts_with("otp:"),
                        "use --application for OTP apps"
                    );
                    module
                }
            };
            pack(&release, &entry, &host, &output, &allow, min_macos)?;
            println!("{}", output.display());
        }
        Action::Inspect { file } => {
            let bundle = Bundle::open(&file)?;
            println!("release={}\nentry={}", bundle.name(), bundle.entry());
            println!("archive_bytes={}", bundle.archive_bytes());
            println!(
                "sha256={}",
                bundle
                    .digest()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            );
        }
    }
    Ok(())
}

fn add_files<W: std::io::Write>(tar: &mut tar::Builder<W>, root: &Path, dir: &Path) -> Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let name = path.strip_prefix(root)?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            tar.append_dir(name, &path)?;
            add_files(tar, root, &path)?;
        } else {
            ensure!(
                kind.is_file(),
                "unsupported link or special file {}",
                path.display()
            );
            tar.append_path_with_name(&path, name)?;
        }
    }
    Ok(())
}

fn codesign(path: &Path, args: &[&str]) -> Result<()> {
    let status = Command::new("/usr/bin/codesign")
        .args(args)
        .arg(path)
        .status()?;
    ensure!(status.success(), "codesign {args:?} returned {status}");
    Ok(())
}

fn pack(
    root: &Path,
    entry: &str,
    host: &Path,
    output: &Path,
    allow: &[PathBuf],
    min_macos: Option<MacOsVersion>,
) -> Result<()> {
    let root = root.canonicalize().context("locate release directory")?;
    let name = root
        .file_name()
        .and_then(|n| n.to_str())
        .context("expected release directory")?;
    let script = root.join("bin").join(name);
    ensure!(
        script.is_file() && script.metadata()?.permissions().mode() & 0o100 != 0,
        "expected executable {}",
        script.display()
    );
    ensure!(
        fs::read_dir(&root)?.flatten().any(|e| e
            .file_name()
            .to_string_lossy()
            .starts_with("erts-")
            && e.path().join("bin/beam.smp").is_file()),
        "release must include ERTS"
    );
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    ensure!(
        !parent.starts_with(&root),
        "output must be outside the release"
    );
    match output.symlink_metadata() {
        Ok(meta) => ensure!(
            meta.is_file() && Bundle::open(output).is_ok(),
            "refusing to replace an unrelated file"
        ),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    let launcher_minimum = tinfoil_native::check_launcher(host)?;
    let plan = Plan::inspect(&root)?;
    let target = plan
        .deployment_target()
        .with_launcher(host, launcher_minimum);
    if let Some(requested) = min_macos {
        target.require_compatible(requested)?;
    }
    eprintln!("{target}");
    let stage = tempfile::tempdir_in(parent)?;
    let staged = stage.path().join("payload");
    let source = if plan.needs_repair() {
        plan.repair(&staged, allow)?;
        &staged
    } else {
        plan.verify_clean()?;
        &root
    };
    let mut tar = tar::Builder::new(zstd::Encoder::new(Vec::new(), 3)?);
    tar.mode(tar::HeaderMode::Deterministic);
    add_files(&mut tar, source, source)?;
    let archive = tar.into_inner()?.finish()?;

    // Only mutate the staged copy. Check both the signature and payload before publishing.
    let path = stage.path().join("launcher");
    fs::copy(host, &path).with_context(|| format!("copy launcher {}", host.display()))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
    codesign(&path, &["--remove-signature"])?;
    let mut bytes = fs::read(&path)?;
    tinfoil_runtime::attach(&mut bytes, name, entry, &archive)?;
    fs::write(&path, bytes)?;
    codesign(&path, &["-s", "-", "-i", name])?;
    codesign(&path, &["--verify", "--strict"])?;
    Bundle::open(&path)?;
    fs::rename(&path, output)?;
    Ok(())
}
