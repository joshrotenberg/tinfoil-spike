//! Adapt the released hexpm-mcp 0.3.10 CLI without changing its source.
use anyhow::Result;
use std::{env, ffi::OsString, os::unix::process::CommandExt};
use tinfoil_runtime::Bundle;

tinfoil_runtime::declare_launcher!();

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let mut command = Bundle::current()?.command()?;
    // Erlang's interactive BREAK prompt otherwise writes to the JSON-RPC stream
    // and waits for a second interrupt. Let the system handle SIGINT instead.
    let mut flags = OsString::from("+B ");
    flags.push(env::var_os("ERL_AFLAGS").unwrap_or_default());
    command.env("ERL_AFLAGS", flags);
    // Cheer switches argv parsers if it sees a Burrito parent. Keep System.argv().
    command
        .env_remove("__BURRITO")
        .env_remove("__BURRITO_BIN_PATH");
    if args.first().is_some_and(|arg| arg == "init") {
        // The installer must copy the outer executable. Respect an explicit override.
        command.arg("init");
        if !has_option(&args, "--binary") {
            command.arg("--binary").arg(env::current_exe()?);
        }
        command.args(&args[1..]);
    } else {
        // The application's plain Mix release defaults to HTTP. Select the
        // standalone default without changing explicit transport choices.
        if !has_option(&args, "--transport") && !has_option(&args, "-t") {
            command.args(["--transport", "stdio"]);
        }
        command.args(args);
    }
    Err(command.exec().into())
}

fn has_option(args: &[OsString], key: &str) -> bool {
    args.iter().take_while(|arg| *arg != "--").any(|arg| {
        arg == key
            || arg
                .as_encoded_bytes()
                .strip_prefix(key.as_bytes())
                .is_some_and(|tail| tail.starts_with(b"="))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognize_only_actual_options_before_the_separator() {
        assert!(has_option(&["-t".into(), "http".into()], "-t"));
        assert!(has_option(&["-t=stdio".into()], "-t"));
        assert!(!has_option(&["-test".into()], "-t"));
        assert!(!has_option(
            &["--".into(), "--transport".into()],
            "--transport"
        ));
    }
}
