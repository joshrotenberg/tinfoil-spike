//! Mix decides which release to build. The helper writes its result to a private
//! sidecar because compiler output, aliases and project code can all print to stdout.
use super::{Adapter, Assembly, Request};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
};

pub(super) struct Mix;

impl Adapter for Mix {
    fn matches(&self, project: &Path) -> bool {
        project.join("mix.exs").is_file()
    }

    fn assemble(&self, project: &Path, stage: &Path, request: Request<'_>) -> Result<Assembly> {
        if let Some(name) = request.release {
            ensure!(tinfoil_runtime::valid_app(name), "invalid --release name");
        }
        let helper = stage.join("assemble.exs");
        fs::write(&helper, include_str!("assemble.exs"))?;
        let mut cmd = Command::new("elixir");
        cmd.current_dir(project)
            .env("MIX_ENV", "prod")
            .env_remove("MIX_EXS")
            .arg(&helper)
            .arg("tinfoil.assemble")
            .arg(stage)
            .arg(request.entry.unwrap_or(""))
            .arg(if request.fetch_deps { "fetch" } else { "skip" })
            .args(request.release)
            .stdout(Stdio::from(std::io::stderr()));
        eprintln!("Building Mix release (MIX_ENV=prod)");
        let status = cmd
            .status()
            .context("start elixir; install Elixir and Mix and check PATH")?;
        ensure!(status.success(), "Mix build failed ({status})");
        let manifest = fs::read_to_string(stage.join("result"))
            .context("Mix did not produce a release descriptor")?;
        let (name, entry) = manifest
            .split_once('\n')
            .context("invalid Mix release descriptor")?;
        ensure!(tinfoil_runtime::valid_app(name), "invalid Mix release name");
        ensure!(
            request.release.is_none_or(|requested| name == requested),
            "Mix assembled an unexpected release: {name}"
        );
        tinfoil_runtime::mix::validate_entry(entry)?;
        let root = stage.join("release").join(name);
        fs::create_dir(stage.join("release"))?;
        fs::rename(stage.join("payload"), &root).context("locate fresh Mix release")?;
        Ok(Assembly {
            root,
            launch: tinfoil_runtime::Launch::MixEval(entry.into()),
        })
    }
}
