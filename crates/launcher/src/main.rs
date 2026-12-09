use std::{env, ffi::OsString, os::unix::process::CommandExt};

use anyhow::Result;
use tinfoil_runtime::Bundle;

// Mark the stock host so the packer rejects unrelated executables.
#[used]
#[cfg_attr(target_os = "macos", unsafe(link_section = "__TEXT,__tfhost_v2"))]
#[cfg_attr(target_os = "linux", unsafe(link_section = ".tinfoil.v2"))]
static TINFOIL_LAUNCHER: u8 = 1;

fn main() -> Result<()> {
    // Keep the marker live when the ELF linker discards unused sections.
    #[cfg(target_os = "linux")]
    std::hint::black_box(&TINFOIL_LAUNCHER);
    let executable = env::current_exe()?;
    let mut command = Bundle::open(&executable)?.command()?;
    // Let one interrupt terminate the CLI without Erlang's interactive BREAK menu.
    let mut flags = OsString::from("+B ");
    flags.push(env::var_os("ERL_AFLAGS").unwrap_or_default());
    Err(command
        .env("ERL_AFLAGS", flags)
        .env("TINFOIL_BIN_PATH", executable)
        .args(env::args_os().skip(1))
        .exec()
        .into())
}
