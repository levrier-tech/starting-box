//! What the installer can observe about the machine it runs on.
//!
//! The checks only see the machine through [`Host`], so that they can be
//! tested against a machine that does not exist.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub trait Host {
    /// The processor architecture, as Rust names it: `x86_64`, `aarch64`, …
    fn arch(&self) -> String;

    /// How many processors the machine offers.
    fn cpus(&self) -> usize;

    /// The content of a text file, when it exists and can be read.
    fn read(&self, path: &Path) -> Option<String>;

    fn exists(&self, path: &Path) -> bool;

    fn is_dir(&self, path: &Path) -> bool;

    /// The space an unprivileged process can still use on the file system
    /// that holds `path`, in bytes.
    fn free_bytes(&self, path: &Path) -> Option<u64>;

    /// Whether a command of that name can be run.
    fn has_command(&self, name: &str) -> bool;
}

/// The machine the installer is running on.
pub struct ThisMachine;

/// Where administration commands live. A user who is not root often does not
/// have them on `PATH`, although root, who runs the installation, does.
const SYSTEM_DIRS: [&str; 3] = ["/usr/local/sbin", "/usr/sbin", "/sbin"];

impl Host for ThisMachine {
    fn arch(&self) -> String {
        std::env::consts::ARCH.to_owned()
    }

    fn cpus(&self) -> usize {
        std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
    }

    fn read(&self, path: &Path) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn free_bytes(&self, path: &Path) -> Option<u64> {
        let stat = rustix::fs::statvfs(path).ok()?;
        stat.f_bavail.checked_mul(stat.f_frsize)
    }

    fn has_command(&self, name: &str) -> bool {
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path)
            .chain(SYSTEM_DIRS.iter().map(PathBuf::from))
            .any(|dir| is_executable(&dir.join(name)))
    }
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
pub mod fake {
    //! A machine made up for a test.

    use std::collections::{BTreeMap, BTreeSet};

    use super::{Host, Path, PathBuf};

    #[derive(Default)]
    pub struct FakeHost {
        pub arch: String,
        pub cpus: usize,
        pub files: BTreeMap<PathBuf, String>,
        pub dirs: BTreeSet<PathBuf>,
        pub free: BTreeMap<PathBuf, u64>,
        pub commands: BTreeSet<String>,
    }

    impl FakeHost {
        pub fn file(mut self, path: &str, content: &str) -> Self {
            self.files.insert(path.into(), content.to_owned());
            self
        }

        pub fn dir(mut self, path: &str) -> Self {
            self.dirs.insert(path.into());
            self
        }

        pub fn free(mut self, path: &str, bytes: u64) -> Self {
            self.free.insert(path.into(), bytes);
            self
        }

        pub fn command(mut self, name: &str) -> Self {
            self.commands.insert(name.to_owned());
            self
        }

        pub fn without_file(mut self, path: &str) -> Self {
            self.files.remove(Path::new(path));
            self
        }

        pub fn without_dir(mut self, path: &str) -> Self {
            self.dirs.remove(Path::new(path));
            self
        }

        pub fn without_command(mut self, name: &str) -> Self {
            self.commands.remove(name);
            self
        }
    }

    impl Host for FakeHost {
        fn arch(&self) -> String {
            self.arch.clone()
        }

        fn cpus(&self) -> usize {
            self.cpus
        }

        fn read(&self, path: &Path) -> Option<String> {
            self.files.get(path).cloned()
        }

        fn exists(&self, path: &Path) -> bool {
            self.files.contains_key(path) || self.dirs.contains(path)
        }

        fn is_dir(&self, path: &Path) -> bool {
            self.dirs.contains(path)
        }

        fn free_bytes(&self, path: &Path) -> Option<u64> {
            self.free.get(path).copied()
        }

        fn has_command(&self, name: &str) -> bool {
            self.commands.contains(name)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_command_every_linux_has() {
        assert!(ThisMachine.has_command("sh"));
    }

    #[test]
    fn does_not_find_a_command_that_does_not_exist() {
        assert!(!ThisMachine.has_command("no-such-command-anywhere"));
    }

    #[test]
    fn measures_the_free_space_of_an_existing_directory() {
        assert!(ThisMachine.free_bytes(Path::new("/")).is_some());
        assert!(
            ThisMachine
                .free_bytes(Path::new("/no/such/directory"))
                .is_none()
        );
    }
}
