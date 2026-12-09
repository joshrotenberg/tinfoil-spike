//! The v1 bundle uses Mix release scripts and Elixir eval expressions.
//! New release formats need an explicit launch protocol before they can run.
use super::valid_app;
use anyhow::{Result, bail, ensure};
use std::{path::Path, process::Command};

enum Entry<'a> {
    Application(&'a str),
    Main(&'a str),
    Escript { app: &'a str, module: &'a str },
}

fn parse(entry: &str) -> Result<Entry<'_>> {
    fn app(name: &str) -> Result<&str> {
        ensure!(valid_app(name), "invalid OTP application name");
        Ok(name)
    }
    fn module(name: &str) -> Result<&str> {
        ensure!(
            name.split('.')
                .all(|part| part.starts_with(|c: char| c.is_ascii_uppercase())
                    && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')),
            "expected a module such as Demo.CLI"
        );
        Ok(name)
    }
    match entry.split_once(':') {
        None => Ok(Entry::Main(module(entry)?)),
        Some(("otp", name)) => Ok(Entry::Application(app(name)?)),
        Some(("escript", rest)) => {
            let Some((name, main)) = rest.split_once(':') else {
                bail!("missing escript module")
            };
            Ok(Entry::Escript {
                app: app(name)?,
                module: module(main)?,
            })
        }
        _ => bail!("invalid Mix entry"),
    }
}

pub fn validate_entry(entry: &str) -> Result<()> {
    parse(entry).map(|_| ())
}

pub(super) fn command(root: &Path, name: &str, entry: &str) -> Result<Command> {
    // Only validated identifiers enter the expression. The release script passes
    // user arguments separately after -- so Elixir sees them in System.argv().
    let expression = match parse(entry)? {
        Entry::Application(app) => format!(
            "{{:ok, _}} = Application.ensure_all_started(:{app}, :permanent)\nProcess.sleep(:infinity)"
        ),
        Entry::Main(module) => format!("{module}.main(System.argv())"),
        Entry::Escript { app, module } => format!(
            "{{:ok, _}} = Application.ensure_all_started(:{app})\n{module}.main(System.argv())"
        ),
    };
    let mut cmd = Command::new(root.join("bin").join(name));
    cmd.env("RELEASE_DISTRIBUTION", "none")
        .arg("eval")
        .arg(expression);
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escript_metadata_requires_two_safe_identifiers() {
        assert!(validate_entry("escript:tool:Tool.CLI").is_ok());
        for entry in [
            "escript:tool",
            "escript::Tool",
            "escript:foo):Tool",
            "escript:foo:Foo.run()",
            "escript:tool:Foo:Bar",
        ] {
            assert!(validate_entry(entry).is_err(), "{entry}");
        }
    }
}
