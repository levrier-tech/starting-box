//! What the installer can change on the machine it runs on.
//!
//! The steps only touch the machine through [`Machine`], so that they can be
//! tested against a machine that does not exist.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::host::{Host, ThisMachine};

/// How a command ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    /// Whether it exited with 0.
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    /// What the command printed, when it succeeded; what it complained
    /// about, when it did not.
    pub fn success(self) -> Result<String, String> {
        if self.ok {
            Ok(self.stdout)
        } else if self.stderr.trim().is_empty() {
            Err(self.stdout.trim().to_owned())
        } else {
            Err(self.stderr.trim().to_owned())
        }
    }
}

pub trait Machine: Host {
    /// Whether the installer may change the system.
    fn is_root(&self) -> bool;

    /// Creates a directory, and those above it that do not exist.
    fn create_dir(&self, path: &Path) -> Result<(), String>;

    /// Puts `content` at `path` with the permissions `mode`. The file is
    /// replaced in one step: nothing ever reads half of it.
    fn write(&self, path: &Path, content: &str, mode: u32) -> Result<(), String>;

    /// Moves the file `from` to `to`, on the same file system, with the
    /// permissions `mode`.
    fn put_in_place(&self, from: &Path, to: &Path, mode: u32) -> Result<(), String>;

    /// Removes a file. Removing one that does not exist is not an error.
    fn remove(&self, path: &Path) -> Result<(), String>;

    /// Runs a command to its end. An error means it could not be started.
    fn run(&self, program: &str, arguments: &[&str]) -> Result<Output, String>;

    /// Waits, between two attempts.
    fn pause(&self, duration: Duration);
}

impl Machine for ThisMachine {
    fn is_root(&self) -> bool {
        rustix::process::geteuid().is_root()
    }

    fn create_dir(&self, path: &Path) -> Result<(), String> {
        std::fs::create_dir_all(path).map_err(|error| failed("create", path, &error))
    }

    fn write(&self, path: &Path, content: &str, mode: u32) -> Result<(), String> {
        let draft = draft_of(path);
        std::fs::write(&draft, content).map_err(|error| failed("write", &draft, &error))?;
        self.put_in_place(&draft, path, mode)
    }

    fn put_in_place(&self, from: &Path, to: &Path, mode: u32) -> Result<(), String> {
        std::fs::set_permissions(from, std::fs::Permissions::from_mode(mode))
            .map_err(|error| failed("set the permissions of", from, &error))?;
        std::fs::rename(from, to).map_err(|error| failed("write", to, &error))
    }

    fn remove(&self, path: &Path) -> Result<(), String> {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(failed("remove", path, &error))
            }
            _ => Ok(()),
        }
    }

    fn run(&self, program: &str, arguments: &[&str]) -> Result<Output, String> {
        let output = Command::new(program)
            .args(arguments)
            .output()
            .map_err(|error| format!("cannot run {program}: {error}"))?;
        Ok(Output {
            ok: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    fn pause(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// Where a file is written before it takes the place of `path`: next to it,
/// so that the move stays on one file system.
fn draft_of(path: &Path) -> std::path::PathBuf {
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(".starting-box");
    path.with_file_name(name)
}

fn failed(action: &str, path: &Path, error: &std::io::Error) -> String {
    format!("cannot {action} {}: {error}", path.display())
}

#[cfg(test)]
pub mod fake {
    //! A machine made up for a test: files in memory, and commands that
    //! behave as the test says.

    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::PathBuf;

    use super::{Duration, Host, Machine, Output, Path};

    /// What a made-up command does: it may read and change the machine.
    pub type Program = Box<dyn Fn(&FakeMachine, &[&str]) -> Output>;

    #[derive(Default)]
    pub struct FakeMachine {
        pub root: bool,
        pub arch: String,
        pub files: RefCell<BTreeMap<PathBuf, (String, u32)>>,
        pub dirs: RefCell<BTreeSet<PathBuf>>,
        pub programs: BTreeMap<String, Program>,
        /// Every command run, as it would be typed.
        pub ran: RefCell<Vec<String>>,
        pub paused: RefCell<Duration>,
    }

    impl FakeMachine {
        pub fn program(
            mut self,
            name: &str,
            program: impl Fn(&FakeMachine, &[&str]) -> Output + 'static,
        ) -> Self {
            self.programs.insert(name.to_owned(), Box::new(program));
            self
        }

        pub fn content(&self, path: &str) -> Option<String> {
            self.files
                .borrow()
                .get(Path::new(path))
                .map(|(content, _)| content.clone())
        }

        pub fn mode(&self, path: &str) -> Option<u32> {
            self.files
                .borrow()
                .get(Path::new(path))
                .map(|(_, mode)| *mode)
        }

        pub fn put(&self, path: &str, content: &str) {
            self.files
                .borrow_mut()
                .insert(path.into(), (content.to_owned(), 0o644));
        }

        /// The commands run whose line starts with `prefix`.
        pub fn ran(&self, prefix: &str) -> Vec<String> {
            self.ran
                .borrow()
                .iter()
                .filter(|line| line.starts_with(prefix))
                .cloned()
                .collect()
        }
    }

    pub fn ok(stdout: &str) -> Output {
        Output {
            ok: true,
            stdout: stdout.to_owned(),
            stderr: String::new(),
        }
    }

    pub fn error(stderr: &str) -> Output {
        Output {
            ok: false,
            stdout: String::new(),
            stderr: stderr.to_owned(),
        }
    }

    impl Host for FakeMachine {
        fn arch(&self) -> String {
            self.arch.clone()
        }

        fn cpus(&self) -> usize {
            4
        }

        fn read(&self, path: &Path) -> Option<String> {
            self.files
                .borrow()
                .get(path)
                .map(|(content, _)| content.clone())
        }

        fn exists(&self, path: &Path) -> bool {
            self.files.borrow().contains_key(path) || self.dirs.borrow().contains(path)
        }

        fn is_dir(&self, path: &Path) -> bool {
            self.dirs.borrow().contains(path)
        }

        fn free_bytes(&self, _path: &Path) -> Option<u64> {
            Some(u64::MAX)
        }

        fn has_command(&self, name: &str) -> bool {
            self.programs.contains_key(name)
        }
    }

    impl Machine for FakeMachine {
        fn is_root(&self) -> bool {
            self.root
        }

        fn create_dir(&self, path: &Path) -> Result<(), String> {
            for ancestor in path.ancestors() {
                self.dirs.borrow_mut().insert(ancestor.to_owned());
            }
            Ok(())
        }

        fn write(&self, path: &Path, content: &str, mode: u32) -> Result<(), String> {
            let parent = path.parent().unwrap_or(Path::new("/"));
            if !self.is_dir(parent) {
                return Err(format!("no directory {}", parent.display()));
            }
            self.files
                .borrow_mut()
                .insert(path.to_owned(), (content.to_owned(), mode));
            Ok(())
        }

        fn put_in_place(&self, from: &Path, to: &Path, mode: u32) -> Result<(), String> {
            let (content, _) = self
                .files
                .borrow_mut()
                .remove(from)
                .ok_or_else(|| format!("no file {}", from.display()))?;
            self.files
                .borrow_mut()
                .insert(to.to_owned(), (content, mode));
            Ok(())
        }

        fn remove(&self, path: &Path) -> Result<(), String> {
            self.files.borrow_mut().remove(path);
            Ok(())
        }

        fn run(&self, program: &str, arguments: &[&str]) -> Result<Output, String> {
            self.ran
                .borrow_mut()
                .push(format!("{program} {}", arguments.join(" ")));
            let behaviour = self
                .programs
                .get(program)
                .ok_or_else(|| format!("cannot run {program}: not found"))?;
            Ok(behaviour(self, arguments))
        }

        fn pause(&self, duration: Duration) {
            *self.paused.borrow_mut() += duration;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_in_one_step_with_its_permissions() {
        let dir = std::env::temp_dir().join(format!("starting-box-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.yaml");

        ThisMachine.write(&path, "first", 0o644).unwrap();
        ThisMachine.write(&path, "second", 0o600).unwrap();
        assert_eq!(ThisMachine.read(&path).as_deref(), Some("second"));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // Nothing is left beside it.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        ThisMachine.remove(&path).unwrap();
        ThisMachine.remove(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn a_command_says_how_it_ended() {
        let output = ThisMachine
            .run("sh", &["-c", "echo out; echo err >&2; exit 3"])
            .unwrap();
        assert!(!output.ok);
        assert_eq!(output.stdout, "out\n");
        assert_eq!(output.clone().success(), Err("err".to_owned()));

        assert_eq!(
            ThisMachine
                .run("sh", &["-c", "echo fine"])
                .unwrap()
                .success(),
            Ok("fine\n".to_owned())
        );
        assert!(ThisMachine.run("no-such-command-anywhere", &[]).is_err());
    }
}
