//! Shared by the stock launcher and arbitrary user-owned Rust binaries.
mod cache;
mod macho;

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{env, fs, path::Path, process::Command};

const MAGIC: &[u8; 8] = b"TFOIL001";
const TRAILER: usize = 32 + 8 + MAGIC.len();

/// Opt a native binary into the v1 launcher protocol.
/// Only the application that owns main() should declare this marker.
#[macro_export]
macro_rules! declare_launcher {
    () => {
        #[used]
        #[unsafe(link_section = "__TEXT,__tfhost_v1")]
        static TINFOIL_LAUNCHER: u8 = 1;
    };
}

fn valid_app(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

fn validate(name: &str, entry: &str) -> Result<()> {
    ensure!(valid_app(name), "invalid release name");
    if let Some(app) = entry.strip_prefix("otp:") {
        ensure!(valid_app(app), "invalid OTP application name");
        return Ok(());
    }
    ensure!(
        entry
            .split('.')
            .all(|part| part.starts_with(|c: char| c.is_ascii_uppercase())
                && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')),
        "expected a module such as Demo.CLI"
    );
    Ok(())
}

/// Pack an already unsigned copy of a launcher. The caller signs the result.
pub fn attach(host: &mut Vec<u8>, name: &str, entry: &str, archive: &[u8]) -> Result<()> {
    validate(name, entry)?;
    ensure!(!host.ends_with(MAGIC), "launcher already bundled");
    let mut payload = format!("{name}\n{entry}\n").into_bytes();
    payload.extend_from_slice(archive);
    let len = payload.len() as u64;
    payload.extend_from_slice(&Sha256::digest(&payload));
    payload.extend_from_slice(&len.to_le_bytes());
    payload.extend_from_slice(MAGIC);
    macho::append(host, &payload)
}

pub struct Bundle {
    name: String,
    entry: String,
    digest: [u8; 32],
    archive: Vec<u8>,
}

impl Bundle {
    pub fn current() -> Result<Self> {
        Self::open(&env::current_exe()?)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let file = fs::read(path).with_context(|| format!("read {}", path.display()))?;
        Self::parse(macho::before_signature(&file)?)
    }

    fn parse(data: &[u8]) -> Result<Self> {
        ensure!(
            data.len() >= TRAILER && data.ends_with(MAGIC),
            "missing Tinfoil v1 trailer"
        );
        let (prefix, trailer) = data.split_at(data.len() - TRAILER);
        let len = usize::from_le_bytes(trailer[32..40].try_into()?);
        let start = prefix
            .len()
            .checked_sub(len)
            .context("invalid payload length")?;
        let body = &prefix[start..];
        let digest: [u8; 32] = Sha256::digest(body).into();
        ensure!(digest == trailer[..32], "payload digest mismatch");
        let mut fields = body.splitn(3, |&b| b == b'\n');
        let name = str::from_utf8(fields.next().context("missing name")?)?;
        let entry = str::from_utf8(fields.next().context("missing entry")?)?;
        let archive = fields.next().context("missing archive")?.to_vec();
        validate(name, entry)?;
        Ok(Self {
            name: name.into(),
            entry: entry.into(),
            digest,
            archive,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn entry(&self) -> &str {
        &self.entry
    }

    pub fn digest(&self) -> &[u8; 32] {
        &self.digest
    }

    pub fn archive_bytes(&self) -> usize {
        self.archive.len()
    }

    /// Prepare the release, leaving argv, I/O and process ownership to the caller.
    pub fn command(&self) -> Result<Command> {
        let root = cache::materialize(&self.archive, &self.digest, &self.name)?;
        let mut cmd = Command::new(root.join("bin").join(&self.name));
        // The Mix release script puts user arguments after -- for eval. "start"
        // discards them. This foreground mode is for apps that own VM shutdown.
        let expression = match self.entry.strip_prefix("otp:") {
            Some(app) => format!(
                "{{:ok, _}} = Application.ensure_all_started(:{app}, :permanent)\nProcess.sleep(:infinity)"
            ),
            None => format!("{}.main(System.argv())", self.entry),
        };
        cmd.env("RELEASE_DISTRIBUTION", "none")
            .arg("eval")
            .arg(expression);
        Ok(cmd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_is_never_arbitrary_elixir_or_a_path() {
        assert!(validate("demo", "Demo.CLI").is_ok());
        assert!(validate("demo", "otp:hexpm_mcp").is_ok());
        assert!(validate("demo", "otp:").is_err());
        assert!(validate("demo", "otp:bad)\nIO.inspect(1)").is_err());
        assert!(validate("../demo", "Demo.CLI").is_err());
        assert!(validate("demo", "Foo.bar()").is_err());
        assert!(validate("demo", "Bad\nName").is_err());
    }

    #[test]
    fn short_and_impossible_payloads_return_errors() {
        assert!(Bundle::parse(MAGIC).is_err());
        let mut bytes = vec![255; 40];
        bytes.extend_from_slice(MAGIC);
        assert!(Bundle::parse(&bytes).is_err());
    }
}
