use std::{env, ffi::OsString, os::unix::process::CommandExt};

use anyhow::Result;
use tinfoil_runtime::Bundle;

tinfoil_runtime::declare_launcher!();

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if matches!(args.as_slice(), [cmd] if cmd == "native") {
        println!("native-only");
        return Ok(());
    }

    let mut command = Bundle::current()?.command()?;
    match args.as_slice() {
        [cmd, name] if cmd == "greet" => {
            let mut greeting = OsString::from("Hello, ");
            greeting.push(name);
            greeting.push("!");
            command.arg("echo").arg(greeting);
        }
        _ => {
            command.args(args);
        }
    }
    Err(command.exec().into())
}
