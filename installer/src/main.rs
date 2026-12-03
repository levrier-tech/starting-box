//! starting-box: install and run Lévrier on your own machine.

mod check;
mod config;
mod host;

use std::path::PathBuf;
use std::process::ExitCode;

use config::Config;

const USAGE: &str = "\
Install and run Lévrier on your own machine.

Usage:
  starting-box check [--config <file>]
  starting-box --help
  starting-box --version

Commands:
  check    Say whether this machine has what the installation needs.
           Changes nothing.

Options:
  --config <file>    The configuration to read
                     [default: /etc/starting-box/config.toml]
";

/// The machine does not have everything the installation needs.
const EXIT_UNMET: u8 = 1;
/// The command line or the configuration could not be understood.
const EXIT_USAGE: u8 = 2;

enum Command {
    Check { config: PathBuf },
    Help,
    Version,
}

fn main() -> ExitCode {
    match parse(lexopt::Parser::from_env()) {
        Ok(Command::Help) => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        Ok(Command::Version) => {
            println!("starting-box {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Ok(Command::Check { config }) => check(&config),
        Err(error) => {
            eprintln!("starting-box: {error}\n\n{USAGE}");
            ExitCode::from(EXIT_USAGE)
        }
    }
}

fn check(path: &std::path::Path) -> ExitCode {
    let config = match Config::load(path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("starting-box: {error}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    println!("Checking this machine for {}\n", path.display());
    let findings = check::run(&host::ThisMachine, &config);
    print!("{}", check::report(&findings));
    if findings.iter().all(check::Finding::is_met) {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(EXIT_UNMET)
    }
}

fn parse(mut parser: lexopt::Parser) -> Result<Command, String> {
    use lexopt::prelude::{Long, Short, Value};

    let mut command = None;
    let mut config = None;
    while let Some(argument) = parser.next().map_err(|error| error.to_string())? {
        match argument {
            Short('h') | Long("help") => return Ok(Command::Help),
            Short('V') | Long("version") => return Ok(Command::Version),
            Long("config") => {
                let value = parser.value().map_err(|error| error.to_string())?;
                config = Some(PathBuf::from(value));
            }
            Value(value) if command.is_none() => command = Some(value),
            other => return Err(other.unexpected().to_string()),
        }
    }
    match command.as_ref().and_then(|command| command.to_str()) {
        Some("check") => Ok(Command::Check {
            config: config.unwrap_or_else(|| PathBuf::from(config::DEFAULT_PATH)),
        }),
        Some(other) => Err(format!("unknown command `{other}`")),
        None if command.is_some() => Err("the command is not valid text".to_owned()),
        None => Err("no command given".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_args(args: &[&str]) -> Result<Command, String> {
        parse(lexopt::Parser::from_args(args.iter().copied()))
    }

    #[test]
    fn check_reads_the_default_configuration() {
        let Ok(Command::Check { config }) = parse_args(&["check"]) else {
            panic!("expected the check command");
        };
        assert_eq!(config, PathBuf::from("/etc/starting-box/config.toml"));
    }

    #[test]
    fn check_reads_the_configuration_it_is_given() {
        for args in [
            &["check", "--config", "here.toml"][..],
            &["--config=here.toml", "check"][..],
        ] {
            let Ok(Command::Check { config }) = parse_args(args) else {
                panic!("expected the check command for {args:?}");
            };
            assert_eq!(config, PathBuf::from("here.toml"));
        }
    }

    #[test]
    fn help_and_version_win_over_the_rest() {
        assert!(matches!(
            parse_args(&["check", "--help"]),
            Ok(Command::Help)
        ));
        assert!(matches!(parse_args(&["-V"]), Ok(Command::Version)));
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        assert_eq!(parse_args(&[]).err().unwrap(), "no command given");
        assert_eq!(
            parse_args(&["install"]).err().unwrap(),
            "unknown command `install`"
        );
        assert!(parse_args(&["check", "--force"]).is_err());
        assert!(parse_args(&["check", "twice"]).is_err());
        assert!(parse_args(&["check", "--config"]).is_err());
    }
}
