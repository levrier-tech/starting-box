//! starting-box: install and run Lévrier on your own machine.

mod apply;
mod check;
mod config;
mod fetch;
mod flux;
mod host;
mod k3s;
mod machine;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use config::Config;
use host::Host;
use machine::Machine;

const USAGE: &str = "\
Install and run Lévrier on your own machine.

Usage:
  starting-box check [--config <file>]
  starting-box apply [--config <file>]
  starting-box --help
  starting-box --version

Commands:
  check    Say whether this machine has what the installation needs.
           Changes nothing.
  apply    Put in place what the configuration describes, as root. Running
           it again changes only what differs.

Options:
  --config <file>    The configuration to read
                     [default: /etc/starting-box/config.toml]
";

/// The machine does not have everything the installation needs.
const EXIT_UNMET: u8 = 1;
/// The command cannot run as asked: the command line or the configuration
/// could not be understood, or it needs to be root and is not.
const EXIT_USAGE: u8 = 2;
/// A step failed. What the steps before it did stays in place.
const EXIT_FAILED: u8 = 3;

enum Command {
    Check { config: PathBuf },
    Apply { config: PathBuf },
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
        Ok(Command::Apply { config }) => apply(&config),
        Err(error) => {
            eprintln!("starting-box: {error}\n\n{USAGE}");
            ExitCode::from(EXIT_USAGE)
        }
    }
}

fn check(path: &Path) -> ExitCode {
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

fn apply(path: &Path) -> ExitCode {
    let config = match Config::load(path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("starting-box: {error}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let machine = host::ThisMachine;
    if !machine.is_root() {
        eprintln!("starting-box: apply changes the system: run it as root, for example with sudo.");
        return ExitCode::from(EXIT_USAGE);
    }

    // Nothing is changed on a machine that lacks something: an installation
    // stopped halfway is harder to understand than one not begun.
    let findings = check::run(&machine, &config);
    if !findings.iter().all(check::Finding::is_met) {
        println!("Checking this machine for {}\n", path.display());
        print!("{}", check::report(&findings));
        eprintln!("\nstarting-box: nothing was changed.");
        return ExitCode::from(EXIT_UNMET);
    }

    let mut steps = match k3s::steps(&config, &machine.arch()) {
        Ok(steps) => steps,
        Err(error) => {
            eprintln!("starting-box: {error}");
            return ExitCode::from(EXIT_FAILED);
        }
    };
    steps.extend(flux::steps());
    println!("Applying {} to this machine\n", path.display());
    match apply::run(&machine, &steps, &mut |line| println!("{line}")) {
        Ok(summary) if summary.done == 0 => {
            println!("\nEverything was already in place: nothing was changed.");
            ExitCode::SUCCESS
        }
        Ok(summary) => {
            println!(
                "\nDone: {} put in place, {} already there.",
                summary.done, summary.in_place
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!(
                "\nstarting-box: {error}\n\nWhat was put in place before that stays. \
                 Running apply again takes it up from here."
            );
            ExitCode::from(EXIT_FAILED)
        }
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
    let config = config.unwrap_or_else(|| PathBuf::from(config::DEFAULT_PATH));
    match command.as_ref().and_then(|command| command.to_str()) {
        Some("check") => Ok(Command::Check { config }),
        Some("apply") => Ok(Command::Apply { config }),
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
    fn apply_reads_its_configuration_as_check_does() {
        let Ok(Command::Apply { config }) = parse_args(&["apply"]) else {
            panic!("expected the apply command");
        };
        assert_eq!(config, PathBuf::from("/etc/starting-box/config.toml"));
        let Ok(Command::Apply { config }) = parse_args(&["apply", "--config", "here.toml"]) else {
            panic!("expected the apply command");
        };
        assert_eq!(config, PathBuf::from("here.toml"));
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
