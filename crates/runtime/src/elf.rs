//! Linux ignores bytes beyond the ELF load segments. Keep the original image
//! intact and place the existing bundle trailer at the physical end of file.
use anyhow::{Context, Result, ensure};
use object::{Architecture, Object, ObjectKind, ObjectSection, read::elf::ElfFile64};

pub(crate) fn bundle_data(buf: &[u8]) -> Result<&[u8]> {
    let elf: ElfFile64<'_> = ElfFile64::parse(buf).context("expected an ELF64 executable")?;
    ensure!(
        elf.architecture() == Architecture::X86_64
            && elf.is_little_endian()
            && matches!(elf.kind(), ObjectKind::Executable | ObjectKind::Dynamic)
            && elf.entry() != 0,
        "expected a Linux x86_64 executable"
    );
    let marker = elf
        .section_by_name(".tinfoil.v2")
        .and_then(|section| section.data().ok());
    ensure!(
        marker == Some(&[1][..]),
        "expected a matching tinfoil-launcher build"
    );
    Ok(buf)
}

pub(crate) fn append(host: &mut Vec<u8>, payload: &[u8]) -> Result<()> {
    bundle_data(host)?;
    host.extend_from_slice(payload);
    Ok(())
}
