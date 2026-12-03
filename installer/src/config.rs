//! The configuration file: everything the installer decides about a machine.
//!
//! Only the settings some step already reads are accepted. A key the
//! installer does not know is an error, not something to ignore: a typo must
//! not silently leave a setting at its default.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Where the configuration is read from when no path is given.
pub const DEFAULT_PATH: &str = "/etc/starting-box/config.toml";

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The one directory under which all data lives, so that it can sit on a
    /// dedicated disk or partition.
    pub data_dir: PathBuf,

    #[serde(default)]
    pub unlock: Unlock,
}

/// How the machine gets its keys back after a restart with nobody present.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Unlock {
    #[serde(default)]
    pub provider: UnlockProvider,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum UnlockProvider {
    /// Nothing is sealed: keys are kept on the disk as they are.
    #[default]
    None,
    /// Keys are sealed by the machine's TPM 2.0.
    Tpm,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Unreadable { path: PathBuf, reason: String },
    Invalid { path: PathBuf, reason: String },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable { path, reason } => {
                write!(
                    f,
                    "cannot read the configuration {}: {reason}",
                    path.display()
                )
            }
            Self::Invalid { path, reason } => {
                write!(
                    f,
                    "the configuration {} is not valid: {reason}",
                    path.display()
                )
            }
        }
    }
}

impl Config {
    /// Reads and validates the configuration at `path`.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let text = std::fs::read_to_string(path).map_err(|error| Error::Unreadable {
            path: path.to_owned(),
            reason: error.to_string(),
        })?;
        Self::parse(&text).map_err(|reason| Error::Invalid {
            path: path.to_owned(),
            reason,
        })
    }

    /// Parses and validates a configuration. The error says what is wrong.
    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Self = toml::from_str(text).map_err(|error| error.message().to_owned())?;
        if !config.data_dir.is_absolute() {
            return Err(format!(
                "data_dir must be an absolute path, not `{}`",
                config.data_dir.display()
            ));
        }
        if config.data_dir.parent().is_none() {
            return Err("data_dir cannot be the root of the file system".to_owned());
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_data_directory_and_defaults_the_rest() {
        let config = Config::parse(r#"data_dir = "/srv/levrier""#).unwrap();
        assert_eq!(config.data_dir, PathBuf::from("/srv/levrier"));
        assert_eq!(config.unlock.provider, UnlockProvider::None);
    }

    #[test]
    fn reads_the_unlock_provider() {
        let config = Config::parse(
            r#"
            data_dir = "/srv/levrier"

            [unlock]
            provider = "tpm"
            "#,
        )
        .unwrap();
        assert_eq!(config.unlock.provider, UnlockProvider::Tpm);
    }

    #[test]
    fn requires_the_data_directory() {
        let error = Config::parse("").unwrap_err();
        assert!(error.contains("data_dir"), "{error}");
    }

    #[test]
    fn refuses_a_relative_data_directory() {
        let error = Config::parse(r#"data_dir = "data""#).unwrap_err();
        assert!(error.contains("absolute"), "{error}");
    }

    #[test]
    fn refuses_the_root_as_data_directory() {
        let error = Config::parse(r#"data_dir = "/""#).unwrap_err();
        assert!(error.contains("root"), "{error}");
    }

    #[test]
    fn refuses_a_key_it_does_not_know() {
        let error = Config::parse(
            r#"
            data_dir = "/srv/levrier"
            data_dri = "/mnt/disk"
            "#,
        )
        .unwrap_err();
        assert!(error.contains("data_dri"), "{error}");
    }

    #[test]
    fn refuses_a_provider_it_does_not_know() {
        let error = Config::parse(
            r#"
            data_dir = "/srv/levrier"

            [unlock]
            provider = "passphrase"
            "#,
        )
        .unwrap_err();
        assert!(error.contains("passphrase"), "{error}");
    }

    #[test]
    fn says_which_file_cannot_be_read() {
        let error = Config::load(Path::new("/nonexistent/config.toml")).unwrap_err();
        assert!(error.to_string().contains("/nonexistent/config.toml"));
    }
}
