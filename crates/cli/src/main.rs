mod build;
mod pack;

use anyhow::{Result, ensure};
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;
use tinfoil_native::{MacOsVersion, Plan};
use tinfoil_runtime::Bundle;

#[derive(Parser)]
#[command(about = "Bundle a BEAM application for Apple Silicon")]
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
    /// Build a standalone executable from the current project (Mix).
    Build {
        /// Select a named release instead of the project's default.
        #[arg(long, value_name = "NAME")]
        release: Option<String>,
        /// Use dependencies already available in the project.
        #[arg(long)]
        no_deps_get: bool,
        /// Write the executable here (default: dist/<release>).
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[command(flatten)]
        options: PackageOptions,
    },
    /// Pack an ERTS-inclusive release with the stock launcher.
    Pack {
        release: PathBuf,
        #[command(flatten)]
        options: PackageOptions,
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Verify the embedded digest and print metadata without running the file.
    Inspect { file: PathBuf },
}

#[derive(Args)]
struct PackageOptions {
    /// Elixir module implementing main/1.
    #[arg(long, conflicts_with = "application")]
    entry: Option<String>,
    /// OTP application to start instead of an Elixir module.
    #[arg(long)]
    application: Option<String>,
    /// Permit bundling libraries and recipe files under this directory. Repeatable.
    #[arg(long)]
    allow: Vec<PathBuf>,
    /// Reject a launcher or payload that cannot declare support for this macOS version.
    #[arg(long, value_name = "VERSION")]
    min_macos: Option<MacOsVersion>,
}

impl PackageOptions {
    fn entry(&self) -> Result<Option<String>> {
        if let Some(module) = &self.entry {
            ensure!(!module.contains(':'), "use --application for OTP apps");
        }
        let entry = self
            .entry
            .clone()
            .or_else(|| self.application.as_ref().map(|app| format!("otp:{app}")));
        if let Some(entry) = &entry {
            tinfoil_runtime::mix::validate_entry(entry)?;
        }
        Ok(entry)
    }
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
        Action::Build {
            release,
            output,
            no_deps_get,
            options,
        } => {
            let output = build::run(release, output, no_deps_get, options)?;
            println!("{}", output.display());
        }
        Action::Pack {
            release,
            options,
            output,
        } => {
            pack::existing(&release, &output, &options)?;
            println!("{}", output.display());
        }
        Action::Inspect { file } => {
            let bundle = Bundle::open(&file)?;
            println!(
                "release={}\nprotocol={}\nentry={}",
                bundle.name(),
                bundle.protocol(),
                bundle.entry()
            );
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
