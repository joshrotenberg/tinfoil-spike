use std::{env, os::unix::process::CommandExt};

use anyhow::Result;
use tinfoil_runtime::Bundle;

tinfoil_runtime::declare_launcher!();

fn main() -> Result<()> {
    let mut command = Bundle::current()?.command()?;
    Err(command.args(env::args_os().skip(1)).exec().into())
}
