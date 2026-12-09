use anyhow::{Context, Result, ensure};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::{env, fs, io};

pub(crate) fn materialize(archive: &[u8], digest: &[u8; 32], name: &str) -> Result<PathBuf> {
    let cache = match env::var_os("TINFOIL_CACHE_DIR") {
        Some(path) => PathBuf::from(path),
        None => PathBuf::from(env::var_os("HOME").context("set HOME or TINFOIL_CACHE_DIR")?)
            .join("Library/Caches/tinfoil-spike"),
    };
    install(&cache, archive, digest, name).with_context(|| format!("cache {}", cache.display()))
}

fn install(cache: &Path, archive: &[u8], digest: &[u8; 32], name: &str) -> Result<PathBuf> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(cache)?;
    let meta = cache.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.permissions().mode() & 0o022 == 0,
        "expected a private cache directory"
    );
    let key: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    let root = cache.join(key);
    match root.symlink_metadata() {
        Ok(_) => {
            return ready(root.clone(), name).with_context(|| {
                format!(
                    "invalid cache entry at {}. Move it aside and relaunch to extract a fresh copy",
                    root.display()
                )
            });
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }

    // Concurrent cold starts may unpack twice. Only a complete tree becomes visible.
    let stage = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(cache)?;
    unpack(archive, stage.path())?;
    fs::File::create_new(stage.path().join(".tinfoil-ready"))?;
    ready(stage.path().to_owned(), name)?;
    match fs::rename(stage.path(), &root) {
        Ok(()) => Ok(root),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::AlreadyExists | io::ErrorKind::DirectoryNotEmpty
            ) =>
        {
            ready(root, name)
        }
        Err(err) => Err(err.into()),
    }
}

fn ready(root: PathBuf, name: &str) -> Result<PathBuf> {
    let bin = root.join("bin");
    ensure!(
        root.symlink_metadata()?.is_dir()
            && root.join(".tinfoil-ready").symlink_metadata()?.is_file()
            && bin.symlink_metadata()?.is_dir(),
        "invalid cached release {}",
        root.display()
    );
    let script = bin.join(name).symlink_metadata()?;
    ensure!(
        script.is_file() && script.permissions().mode() & 0o100 != 0,
        "expected executable bin/{name}"
    );
    Ok(root)
}

fn unpack(bytes: &[u8], stage: &Path) -> Result<()> {
    let mut archive = tar::Archive::new(zstd::Decoder::new(bytes)?);
    archive.set_overwrite(false);
    archive.set_mask(0o077);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        ensure!(
            kind.is_file() || kind.is_dir(),
            "unsupported release entry {:?}",
            entry.path()?
        );
        ensure!(
            entry
                .path()?
                .components()
                .all(|p| matches!(p, Component::Normal(_) | Component::CurDir)),
            "unsafe release path {:?}",
            entry.path()?
        );
        ensure!(
            entry.unpack_in(stage)?,
            "release path escapes staging directory"
        );
    }
    // Read through the frame trailer even if the tar end marker came first.
    io::copy(&mut archive.into_inner(), &mut io::sink())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(kind: tar::EntryType) -> Vec<u8> {
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(kind);
        header.set_mode(0o755);
        header.set_size(0);
        tar.append_data(&mut header, "./bin/demo", io::empty())
            .unwrap();
        zstd::encode_all(tar.into_inner().unwrap().as_slice(), 1).unwrap()
    }

    #[test]
    fn concurrent_cold_starts_publish_one_release() {
        let parent = tempfile::tempdir().unwrap();
        let cache = parent.path().join("cache");
        let archive = payload(tar::EntryType::Regular);
        let run = || install(&cache, &archive, &[0xab; 32], "demo").unwrap();
        std::thread::scope(|s| {
            let other = s.spawn(run);
            assert_eq!(run(), other.join().unwrap());
        });
        assert_eq!(cache.read_dir().unwrap().count(), 1);
        assert_eq!(run(), cache.join("ab".repeat(32)));
    }

    #[test]
    fn links_and_incomplete_trees_cannot_be_published_or_reused() {
        let parent = tempfile::tempdir().unwrap();
        let cache = parent.path().join("cache");
        let run = |kind| install(&cache, &payload(kind), &[0; 32], "demo");
        assert!(run(tar::EntryType::Symlink).is_err());
        assert_eq!(cache.read_dir().unwrap().count(), 0);
        let root = cache.join("00".repeat(32));
        fs::create_dir(&root).unwrap();
        assert!(run(tar::EntryType::Regular).is_err());
        fs::remove_dir(&root).unwrap();
        std::os::unix::fs::symlink(parent.path(), &root).unwrap();
        assert!(run(tar::EntryType::Regular).is_err());
    }
}
