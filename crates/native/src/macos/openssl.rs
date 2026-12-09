//! Runtime-only inputs that Mach-O load commands cannot describe.
//! This recipe covers the Homebrew OpenSSL 3/4 layout used by native OTP builds.
use super::{NATIVE, macho};
use anyhow::{Context, Result, ensure};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

const HOOK: &str = r#"
# Tinfoil OpenSSL
export OPENSSL_MODULES="$RELEASE_ROOT/native"
export OPENSSL_CONF="${OPENSSL_CONF:-$OPENSSL_MODULES/openssl.cnf}"
"#;
const LICENSE: &str = "OpenSSL-LICENSE.txt";
const PROVIDER: &str = "legacy.dylib";

pub(super) struct Recipe {
    pub provider: PathBuf,
    pub license: PathBuf,
}

pub(super) fn is_libcrypto(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|s| s.to_str()),
        Some("libcrypto.3.dylib" | "libcrypto.4.dylib")
    )
}

pub(super) fn is_otp_crypto(path: &Path) -> bool {
    let Ok(app) = path.strip_prefix("lib") else {
        return false;
    };
    let Some(name) = app.iter().next().and_then(|s| s.to_str()) else {
        return false;
    };
    let Some(version) = name.strip_prefix("crypto-") else {
        return false;
    };
    version
        .split('.')
        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        && app == Path::new(name).join("priv/lib/crypto.so")
}

fn env_script(root: &Path) -> Result<PathBuf> {
    let releases = root.join("releases");
    let data = fs::read_to_string(releases.join("start_erl.data"))
        .context("OpenSSL recipe requires a Mix release")?;
    let version = data
        .split_whitespace()
        .nth(1)
        .context("missing release version")?;
    ensure!(
        version != "." && version != ".." && !version.contains('/'),
        "invalid release version"
    );
    let path = releases.join(version).join("env.sh");
    ensure!(path.is_file(), "missing {}", path.display());
    Ok(path)
}

impl Recipe {
    // All three paths were canonicalized at discovery. Compare against literal names
    // inside one active keg, so a symlink to another file cannot expand permission.
    pub fn homebrew_files<'a>(
        &'a self,
        library: &'a Path,
        homebrew: &Path,
    ) -> Option<[&'a Path; 3]> {
        let formula = match library.file_name()?.to_str()? {
            "libcrypto.3.dylib" => "openssl@3",
            "libcrypto.4.dylib" => "openssl@4",
            _ => return None,
        };
        let keg = homebrew.join("opt").join(formula).canonicalize().ok()?;
        if keg.parent()? != homebrew.join("Cellar").join(formula)
            || library != keg.join("lib").join(library.file_name()?)
            || self.provider != keg.join("lib/ossl-modules").join(PROVIDER)
            || self.license != keg.join("LICENSE.txt")
        {
            return None;
        }
        Some([library, &self.provider, &self.license])
    }

    pub fn discover(library: &Path, root: &Path) -> Result<Self> {
        let dir = library.parent().context("no OpenSSL lib directory")?;
        let prefix = dir.parent().context("no OpenSSL prefix")?;
        let license = prefix
            .join("LICENSE.txt")
            .canonicalize()
            .with_context(|| format!("missing OpenSSL LICENSE.txt under {}", prefix.display()))?;
        let provider = dir.join("ossl-modules").join(PROVIDER);
        let provider = provider.canonicalize().with_context(|| {
            format!(
                "OpenSSL recipe requires a legacy provider at {}",
                provider.display()
            )
        })?;
        ensure!(
            provider.file_name().is_some_and(|p| p == PROVIDER),
            "unsupported OpenSSL provider name"
        );
        let image = macho::read(&provider)?.context("expected a Mach-O OpenSSL provider")?;
        ensure!(
            image.imports.iter().any(|s| Path::new(s).is_absolute()
                && Path::new(s).canonicalize().is_ok_and(|p| p == library)),
            "legacy provider does not reference the selected libcrypto build"
        );
        env_script(root)?;
        Ok(Self { provider, license })
    }

    pub fn apply(&self, tree: &Path) -> Result<()> {
        let dir = tree.join(NATIVE);
        ensure!(
            !dir.join(LICENSE).exists() && !dir.join("openssl.cnf").exists(),
            "OpenSSL recipe conflicts with existing release files"
        );
        fs::copy(&self.license, dir.join(LICENSE))?;
        fs::write(dir.join("openssl.cnf"), "# Use the OpenSSL defaults.\n")?;
        let path = env_script(tree)?;
        let mut script = fs::read_to_string(&path)?;
        script.push_str(HOOK);
        fs::write(path, script)?;
        Ok(())
    }
}

pub(super) fn verify(root: &Path) -> Result<()> {
    let dir = root.join(NATIVE);
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(&dir)? {
        let name = entry?.file_name();
        if !is_libcrypto(Path::new(&name)) {
            continue;
        }
        let script = fs::read_to_string(env_script(root)?)?;
        ensure!(
            script.contains(HOOK)
                && dir.join(LICENSE).is_file()
                && dir.join("openssl.cnf").is_file(),
            "incomplete OpenSSL runtime files or missing environment hook"
        );
        let provider = dir.join(PROVIDER);
        ensure!(
            provider.is_file(),
            "missing bundled OpenSSL legacy provider"
        );
        let image = macho::read(&provider)?.context("invalid bundled OpenSSL legacy provider")?;
        let expected = format!("@loader_path/{}", name.to_string_lossy());
        ensure!(
            image.imports.contains(&expected),
            "bundled legacy provider must load {expected}"
        );
    }
    Ok(())
}

impl fmt::Display for Recipe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "OpenSSL: include legacy provider, env.sh, openssl.cnf, license {}",
            self.license.display()
        )
    }
}
