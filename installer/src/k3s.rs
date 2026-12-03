//! k3s: the small Kubernetes that every service of an installation runs in.
//!
//! One program, downloaded from its release and checked against the checksum
//! written here, a configuration that keeps all its data under `data_dir`,
//! and a systemd service that starts it at boot.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::apply::Step;
use crate::config::Config;
use crate::machine::Machine;

/// The release installed. Moving to another one is changing this and the
/// checksums below, taken from the `sha256sum-<arch>.txt` files of the
/// release: the next run replaces the program and restarts the service.
pub const VERSION: &str = "v1.37.3+k3s1";

struct Release {
    /// The processor, as Rust names it.
    arch: &'static str,
    /// The file of the release that holds the program for it.
    file: &'static str,
    sha256: &'static str,
}

const RELEASES: [Release; 2] = [
    Release {
        arch: "x86_64",
        file: "k3s",
        sha256: "08ff1663d3e1aa392785c3d8928a33b296ccb6753037e00b490ce35a9810ec3c",
    },
    Release {
        arch: "aarch64",
        file: "k3s-arm64",
        sha256: "7bbdc4f00188922273a26ab6309a9faa5ae197bd9665a2c30f9449a51693af84",
    },
];

const PROGRAM: &str = "/usr/local/bin/k3s";
const CONFIGURATION: &str = "/etc/rancher/k3s/config.yaml";
const UNIT: &str = "/etc/systemd/system/k3s.service";
const SERVICE: &str = "k3s.service";

/// Written once the service has started with the program, the configuration
/// and the unit as they are, and removed before any of them changes. systemd
/// knows that a service runs, not whether it has read the files as they are
/// now: without this, a run interrupted between writing a file and
/// restarting the service would never restart it.
const STARTED: &str = "/var/lib/starting-box/k3s.started";
const STARTED_CONTENT: &str = "\
k3s was restarted after starting-box last changed its program, its
configuration or its service. Removing this file makes the next
`starting-box apply` restart it.
";

/// How long the node may take to be ready after the service started: the
/// first start pulls the images of the system.
const READY_ATTEMPTS: u32 = 60;
const READY_EVERY: Duration = Duration::from_secs(5);

/// The unit the k3s project installs, without its environment files: the
/// configuration file says everything.
const UNIT_CONTENT: &str = "\
# Written by starting-box: changes made here are replaced.
[Unit]
Description=Lightweight Kubernetes
Documentation=https://k3s.io
Wants=network-online.target
After=network-online.target

[Install]
WantedBy=multi-user.target

[Service]
Type=notify
KillMode=process
Delegate=yes
User=root
LimitNOFILE=1048576
LimitNPROC=infinity
LimitCORE=infinity
TasksMax=infinity
TimeoutStartSec=0
Restart=always
RestartSec=5s
ExecStartPre=-/sbin/modprobe br_netfilter
ExecStartPre=-/sbin/modprobe overlay
ExecStart=/usr/local/bin/k3s server
";

/// The steps that put k3s in place on a machine of processor `arch`.
pub fn steps(config: &Config, arch: &str) -> Result<Vec<Box<dyn Step>>, String> {
    let release = RELEASES
        .iter()
        .find(|release| release.arch == arch)
        .ok_or_else(|| format!("k3s is not installed on a {arch} processor"))?;
    let configuration = configuration(&config.data_dir)?;
    Ok(vec![
        Box::new(DataDir {
            path: config.data_dir.clone(),
        }),
        Box::new(Program {
            // `+` must be written %2B in the address of a release.
            url: format!(
                "https://github.com/k3s-io/k3s/releases/download/{}/{}",
                VERSION.replace('+', "%2B"),
                release.file
            ),
            sha256: release.sha256,
        }),
        Box::new(File {
            what: "the configuration of k3s",
            path: CONFIGURATION,
            content: configuration,
            // Nobody but root has a reason to read it.
            mode: 0o600,
        }),
        Box::new(File {
            what: "the service of k3s",
            path: UNIT,
            content: UNIT_CONTENT.to_owned(),
            mode: 0o644,
        }),
        Box::new(Service),
    ])
}

/// The configuration of k3s for an installation whose data lives in
/// `data_dir`.
fn configuration(data_dir: &Path) -> Result<String, String> {
    let data_dir = data_dir
        .to_str()
        .ok_or("data_dir must be written in UTF-8 for k3s to read it")?;
    // A YAML string between double quotes, where only these two characters
    // need a backslash.
    let quoted = |path: String| format!("\"{}\"", path.replace('\\', "\\\\").replace('"', "\\\""));
    Ok(format!(
        "\
# Written by starting-box from its own configuration: edit that one.

# The state of the cluster, its images and the volumes of the services live
# under the data directory of the installation.
data-dir: {}
default-local-storage-path: {}

# What the cluster stores as secrets is encrypted on the disk.
secrets-encryption: true

# Both would listen on ports 80 and 443 of the machine. An installation is
# reached through a tunnel and opens no port for it.
disable:
  - traefik
  - servicelb
",
        quoted(format!("{data_dir}/k3s")),
        quoted(format!("{data_dir}/volumes")),
    ))
}

struct DataDir {
    path: PathBuf,
}

impl Step for DataDir {
    fn name(&self) -> String {
        format!("the data directory {}", self.path.display())
    }

    fn pending(&self, machine: &dyn Machine) -> Result<Option<String>, String> {
        Ok((!machine.is_dir(&self.path)).then(|| "it does not exist".to_owned()))
    }

    fn apply(&self, machine: &dyn Machine) -> Result<(), String> {
        machine.create_dir(&self.path)
    }
}

struct Program {
    url: String,
    sha256: &'static str,
}

impl Step for Program {
    fn name(&self) -> String {
        format!("k3s {VERSION} in {PROGRAM}")
    }

    fn pending(&self, machine: &dyn Machine) -> Result<Option<String>, String> {
        let program = Path::new(PROGRAM);
        if !machine.exists(program) {
            return Ok(Some("not installed".to_owned()));
        }
        Ok((sha256(machine, program)? != self.sha256)
            .then(|| "another version is installed".to_owned()))
    }

    fn apply(&self, machine: &dyn Machine) -> Result<(), String> {
        let program = Path::new(PROGRAM);
        let download = program.with_file_name(".k3s.starting-box");
        machine.remove(Path::new(STARTED))?;
        machine.create_dir(program.parent().unwrap_or(Path::new("/")))?;
        let downloaded = machine
            .run(
                "curl",
                &[
                    "--fail",
                    "--location",
                    "--silent",
                    "--show-error",
                    // A release is served over https, wherever it redirects.
                    "--proto",
                    "=https",
                    "--proto-redir",
                    "=https",
                    "--output",
                    &download.to_string_lossy(),
                    &self.url,
                ],
            )?
            .success()
            .map_err(|reason| format!("cannot download {}: {reason}", self.url));
        // What was downloaded becomes the program only if it is, bit for
        // bit, the release this installer was written for.
        let verified = downloaded.and_then(|_| {
            let found = sha256(machine, &download)?;
            if found == self.sha256 {
                Ok(())
            } else {
                Err(format!(
                    "{} is not the file expected: its checksum is {found}, not {}. Nothing was installed.",
                    self.url, self.sha256
                ))
            }
        });
        if let Err(reason) = verified {
            machine.remove(&download)?;
            return Err(reason);
        }
        machine.put_in_place(&download, program, 0o755)
    }
}

/// The SHA-256 of a file, as `sha256sum` prints it.
fn sha256(machine: &dyn Machine, path: &Path) -> Result<String, String> {
    let printed = machine
        .run("sha256sum", &[&path.to_string_lossy()])?
        .success()
        .map_err(|reason| format!("cannot read the checksum of {}: {reason}", path.display()))?;
    printed
        .split_whitespace()
        .next()
        .map(str::to_owned)
        .ok_or_else(|| format!("sha256sum printed nothing for {}", path.display()))
}

/// A file the service reads when it starts, written whole.
struct File {
    what: &'static str,
    path: &'static str,
    content: String,
    mode: u32,
}

impl Step for File {
    fn name(&self) -> String {
        format!("{} in {}", self.what, self.path)
    }

    fn pending(&self, machine: &dyn Machine) -> Result<Option<String>, String> {
        Ok(match machine.read(Path::new(self.path)) {
            None => Some("not written".to_owned()),
            Some(content) if content != self.content => Some("it differs".to_owned()),
            Some(_) => None,
        })
    }

    fn apply(&self, machine: &dyn Machine) -> Result<(), String> {
        let path = Path::new(self.path);
        machine.remove(Path::new(STARTED))?;
        machine.create_dir(path.parent().unwrap_or(Path::new("/")))?;
        machine.write(path, &self.content, self.mode)
    }
}

/// k3s running, started at boot, and started with the program, the
/// configuration and the unit as they are now.
struct Service;

impl Step for Service {
    fn name(&self) -> String {
        "k3s running, and started at boot".to_owned()
    }

    fn pending(&self, machine: &dyn Machine) -> Result<Option<String>, String> {
        let answer = |question: &str| -> Result<String, String> {
            Ok(machine
                .run("systemctl", &[question, SERVICE])?
                .stdout
                .trim()
                .to_owned())
        };
        if answer("is-enabled")? != "enabled" {
            return Ok(Some("not started at boot".to_owned()));
        }
        if answer("is-active")? != "active" {
            return Ok(Some("not running".to_owned()));
        }
        if !machine.exists(Path::new(STARTED)) {
            return Ok(Some("not restarted since its files changed".to_owned()));
        }
        Ok(None)
    }

    fn apply(&self, machine: &dyn Machine) -> Result<(), String> {
        let systemctl = |arguments: &[&str]| -> Result<(), String> {
            machine
                .run("systemctl", arguments)?
                .success()
                .map(|_| ())
                .map_err(|reason| {
                    format!(
                        "systemctl {} failed: {reason}. `journalctl -u {SERVICE}` says why.",
                        arguments.join(" ")
                    )
                })
        };
        systemctl(&["daemon-reload"])?;
        systemctl(&["enable", SERVICE])?;
        systemctl(&["restart", SERVICE])?;

        // The service is started; the node registers a moment later.
        let mut last = String::new();
        for attempt in 0..READY_ATTEMPTS {
            if attempt > 0 {
                machine.pause(READY_EVERY);
            }
            let ready = machine.run(
                PROGRAM,
                &[
                    "kubectl",
                    "wait",
                    "--for=condition=Ready",
                    "node",
                    "--all",
                    "--timeout=10s",
                ],
            )?;
            match ready.success() {
                Ok(_) => {
                    let record = Path::new(STARTED);
                    machine.create_dir(record.parent().unwrap_or(Path::new("/")))?;
                    return machine.write(record, STARTED_CONTENT, 0o644);
                }
                Err(reason) => last = reason,
            }
        }
        Err(format!(
            "the node is still not ready: {last}. `journalctl -u {SERVICE}` says why."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apply::{self, Summary};
    use crate::host::Host;
    use crate::machine::Output;
    use crate::machine::fake::{FakeMachine, error, ok};

    const X86_64: &str = "08ff1663d3e1aa392785c3d8928a33b296ccb6753037e00b490ce35a9810ec3c";
    const AARCH64: &str = "7bbdc4f00188922273a26ab6309a9faa5ae197bd9665a2c30f9449a51693af84";

    fn config(data_dir: &str) -> Config {
        Config::parse(&format!("data_dir = \"{data_dir}\"")).unwrap()
    }

    /// The value that follows `name` on a command line.
    fn option<'a>(arguments: &[&'a str], name: &str) -> &'a str {
        let at = arguments
            .iter()
            .position(|argument| *argument == name)
            .unwrap();
        arguments[at + 1]
    }

    /// A machine with nothing installed, where the release can be
    /// downloaded, systemd answers, and the node is ready at once. The state
    /// of the made-up systemd lives in files under `/fake`.
    fn blank() -> FakeMachine {
        FakeMachine {
            root: true,
            arch: "x86_64".to_owned(),
            ..FakeMachine::default()
        }
        .program("curl", |machine, arguments| {
            let url = *arguments.last().unwrap();
            let content = match url {
                "https://github.com/k3s-io/k3s/releases/download/v1.37.3%2Bk3s1/k3s" => {
                    "k3s for x86_64"
                }
                "https://github.com/k3s-io/k3s/releases/download/v1.37.3%2Bk3s1/k3s-arm64" => {
                    "k3s for aarch64"
                }
                _ => return error("curl: (22) The requested URL returned error: 404"),
            };
            let content = machine
                .content("/fake/served-instead")
                .unwrap_or(content.to_owned());
            machine.put(option(arguments, "--output"), &content);
            ok("")
        })
        .program("sha256sum", |machine, arguments| {
            let checksum = match machine.content(arguments[0]).as_deref() {
                Some("k3s for x86_64") => X86_64,
                Some("k3s for aarch64") => AARCH64,
                Some(_) => "0000000000000000000000000000000000000000000000000000000000000000",
                None => return error("sha256sum: No such file or directory"),
            };
            ok(&format!("{checksum}  {}\n", arguments[0]))
        })
        .program("systemctl", |machine, arguments| match arguments {
            ["is-enabled", _] if machine.content("/fake/enabled").is_some() => ok("enabled\n"),
            ["is-enabled", _] => Output {
                ok: false,
                stdout: "disabled\n".to_owned(),
                stderr: String::new(),
            },
            ["is-active", _] if machine.content("/fake/active").is_some() => ok("active\n"),
            ["is-active", _] => Output {
                ok: false,
                stdout: "inactive\n".to_owned(),
                stderr: String::new(),
            },
            ["daemon-reload"] => ok(""),
            ["enable", _] => {
                machine.put("/fake/enabled", "");
                ok("")
            }
            ["restart", _] if machine.content("/fake/broken").is_some() => error(
                "Job for k3s.service failed because the control process exited with error code.",
            ),
            ["restart", _] => {
                machine.put("/fake/active", "");
                ok("")
            }
            _ => error("systemctl: unknown operation"),
        })
        .program(PROGRAM, |machine, _| {
            if machine.content("/fake/never-ready").is_some() {
                error("error: no matching resources found")
            } else {
                ok("node/machine condition met\n")
            }
        })
    }

    fn apply(machine: &FakeMachine, config: &Config) -> Result<Summary, String> {
        let steps = steps(config, &machine.arch)?;
        apply::run(machine, &steps, &mut |_| {})
    }

    /// The commands that change something, among those run.
    fn changes(machine: &FakeMachine) -> Vec<String> {
        let mut changes = machine.ran("curl");
        for operation in ["daemon-reload", "enable", "restart"] {
            changes.extend(machine.ran(&format!("systemctl {operation}")));
        }
        changes
    }

    #[test]
    fn a_blank_machine_gets_k3s_and_a_second_run_changes_nothing() {
        let machine = blank();
        let config = config("/srv/levrier");

        assert_eq!(
            apply(&machine, &config),
            Ok(Summary {
                done: 5,
                in_place: 0
            })
        );
        assert!(machine.is_dir(Path::new("/srv/levrier")));
        assert_eq!(machine.content(PROGRAM).as_deref(), Some("k3s for x86_64"));
        assert_eq!(machine.mode(PROGRAM), Some(0o755));
        assert_eq!(machine.mode(CONFIGURATION), Some(0o600));
        assert_eq!(machine.content(UNIT).as_deref(), Some(UNIT_CONTENT));
        assert_eq!(
            changes(&machine),
            [
                "curl --fail --location --silent --show-error --proto =https --proto-redir =https \
                 --output /usr/local/bin/.k3s.starting-box \
                 https://github.com/k3s-io/k3s/releases/download/v1.37.3%2Bk3s1/k3s",
                "systemctl daemon-reload",
                "systemctl enable k3s.service",
                "systemctl restart k3s.service",
            ]
        );
        // Nothing is left of the download.
        assert!(
            machine
                .content("/usr/local/bin/.k3s.starting-box")
                .is_none()
        );

        machine.ran.borrow_mut().clear();
        assert_eq!(
            apply(&machine, &config),
            Ok(Summary {
                done: 0,
                in_place: 5
            })
        );
        assert_eq!(changes(&machine), Vec::<String>::new());
    }

    #[test]
    fn the_configuration_keeps_the_data_under_the_data_directory() {
        assert_eq!(
            configuration(Path::new("/srv/levrier")).unwrap(),
            "\
# Written by starting-box from its own configuration: edit that one.

# The state of the cluster, its images and the volumes of the services live
# under the data directory of the installation.
data-dir: \"/srv/levrier/k3s\"
default-local-storage-path: \"/srv/levrier/volumes\"

# What the cluster stores as secrets is encrypted on the disk.
secrets-encryption: true

# Both would listen on ports 80 and 443 of the machine. An installation is
# reached through a tunnel and opens no port for it.
disable:
  - traefik
  - servicelb
"
        );
        let odd = configuration(Path::new("/srv/my \"data\"\\here")).unwrap();
        assert!(
            odd.contains(r#"data-dir: "/srv/my \"data\"\\here/k3s""#),
            "{odd}"
        );
    }

    #[test]
    fn each_processor_gets_its_own_program() {
        let mut machine = blank();
        machine.arch = "aarch64".to_owned();
        apply(&machine, &config("/srv/levrier")).unwrap();
        assert_eq!(machine.content(PROGRAM).as_deref(), Some("k3s for aarch64"));
        assert!(machine.ran("curl")[0].ends_with("/v1.37.3%2Bk3s1/k3s-arm64"));

        machine.arch = "riscv64".to_owned();
        assert_eq!(
            apply(&machine, &config("/srv/levrier")),
            Err("k3s is not installed on a riscv64 processor".to_owned())
        );
    }

    #[test]
    fn a_download_that_is_not_the_release_is_not_installed() {
        let machine = blank();
        machine.put("/fake/served-instead", "something else");
        let error = apply(&machine, &config("/srv/levrier")).unwrap_err();
        assert!(error.contains("is not the file expected"), "{error}");
        assert!(error.contains("Nothing was installed"), "{error}");
        assert!(machine.content(PROGRAM).is_none());
        assert!(
            machine
                .content("/usr/local/bin/.k3s.starting-box")
                .is_none()
        );
        // Nothing after it ran: no service was written or started.
        assert!(machine.content(UNIT).is_none());
        assert_eq!(machine.ran("systemctl restart"), Vec::<String>::new());
    }

    #[test]
    fn a_download_that_fails_says_so_and_leaves_nothing() {
        let machine = blank().program("curl", |_, _| {
            error("curl: (6) Could not resolve host: github.com")
        });
        let error = apply(&machine, &config("/srv/levrier")).unwrap_err();
        assert!(
            error.contains("cannot download https://github.com/k3s-io/k3s/"),
            "{error}"
        );
        assert!(error.contains("Could not resolve host"), "{error}");
        assert!(machine.content(PROGRAM).is_none());
    }

    #[test]
    fn another_version_is_replaced_and_the_service_restarted() {
        let machine = blank();
        let config = config("/srv/levrier");
        apply(&machine, &config).unwrap();
        machine.put(PROGRAM, "k3s of last year");
        machine.ran.borrow_mut().clear();

        assert_eq!(
            apply(&machine, &config),
            Ok(Summary {
                done: 2,
                in_place: 3
            })
        );
        assert_eq!(machine.content(PROGRAM).as_deref(), Some("k3s for x86_64"));
        assert_eq!(machine.ran("systemctl restart").len(), 1);
    }

    #[test]
    fn a_changed_configuration_restarts_the_service_and_downloads_nothing() {
        let machine = blank();
        apply(&machine, &config("/srv/levrier")).unwrap();
        machine.ran.borrow_mut().clear();

        let moved = config("/mnt/disk/levrier");
        assert_eq!(
            apply(&machine, &moved),
            Ok(Summary {
                done: 3,
                in_place: 2
            })
        );
        assert!(
            machine
                .content(CONFIGURATION)
                .unwrap()
                .contains("/mnt/disk/levrier/k3s")
        );
        assert_eq!(machine.ran("curl"), Vec::<String>::new());
        assert_eq!(machine.ran("systemctl restart").len(), 1);
    }

    #[test]
    fn a_run_interrupted_before_the_restart_is_finished_by_the_next() {
        let machine = blank();
        apply(&machine, &config("/srv/levrier")).unwrap();
        // The files of another configuration are written, and the run stops
        // there: the service still runs with the earlier ones.
        let moved = config("/mnt/disk/levrier");
        let all = steps(&moved, "x86_64").unwrap();
        for step in &all[..4] {
            if step.pending(&machine).unwrap().is_some() {
                step.apply(&machine).unwrap();
            }
        }
        machine.ran.borrow_mut().clear();

        assert_eq!(
            apply(&machine, &moved),
            Ok(Summary {
                done: 1,
                in_place: 4
            })
        );
        assert_eq!(machine.ran("systemctl restart").len(), 1);
    }

    #[test]
    fn a_service_that_does_not_start_is_an_error_that_says_where_to_look() {
        let machine = blank();
        machine.put("/fake/broken", "");
        let error = apply(&machine, &config("/srv/levrier")).unwrap_err();
        assert!(
            error.contains("systemctl restart k3s.service failed"),
            "{error}"
        );
        assert!(error.contains("journalctl -u k3s.service"), "{error}");
        assert!(machine.content(STARTED).is_none());
    }

    #[test]
    fn a_node_that_never_gets_ready_is_waited_for_then_given_up() {
        let machine = blank();
        machine.put("/fake/never-ready", "");
        let error = apply(&machine, &config("/srv/levrier")).unwrap_err();
        assert!(error.contains("the node is still not ready"), "{error}");
        assert!(error.contains("no matching resources found"), "{error}");
        assert_eq!(*machine.paused.borrow(), READY_EVERY * (READY_ATTEMPTS - 1));
        // Not recorded as started: the next run tries again.
        assert!(machine.content(STARTED).is_none());
    }
}
