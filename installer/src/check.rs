//! What a machine must have before anything is installed on it.
//!
//! The installer never installs a package on the host: it says what is
//! missing and how to get it, and stops. Checking changes nothing.

use std::path::Path;

use crate::config::{Config, UnlockProvider};
use crate::host::Host;

/// The processors k3s and the images of the distribution are built for.
const ARCHITECTURES: [&str; 2] = ["x86_64", "aarch64"];

/// What k3s asks of a server node: 2 cores and 2 GB. The services need room on
/// top of that, so this is a floor, not a recommendation.
const MIN_CPUS: usize = 2;

/// A machine sold with 2 GB reports a little less, because the firmware and
/// the kernel keep some: 1.8 GB is accepted as 2.
const MIN_MEMORY_KIB: u64 = 1_800 * 1024;

/// Room for the images and the first data. A floor as well.
const MIN_FREE_BYTES: u64 = 10 * 1024 * 1024 * 1024;

/// The control groups the kubelet accounts with.
const CGROUP_CONTROLLERS: [&str; 4] = ["cpu", "cpuset", "memory", "pids"];

/// Commands the installation runs, with the package that provides each on the
/// common distributions.
const COMMANDS: [(&str, &str); 3] = [
    ("curl", "curl"),
    ("sha256sum", "coreutils"),
    ("systemctl", "systemd"),
];

#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    /// What is required, in a few words.
    pub requirement: String,
    pub outcome: Outcome,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The requirement is met; the text says what was found.
    Met(String),
    /// The requirement is not met: what was found instead, and what to do.
    Unmet { found: String, fix: String },
}

impl Finding {
    fn met(requirement: impl Into<String>, found: impl Into<String>) -> Self {
        Self {
            requirement: requirement.into(),
            outcome: Outcome::Met(found.into()),
        }
    }

    fn unmet(
        requirement: impl Into<String>,
        found: impl Into<String>,
        fix: impl Into<String>,
    ) -> Self {
        Self {
            requirement: requirement.into(),
            outcome: Outcome::Unmet {
                found: found.into(),
                fix: fix.into(),
            },
        }
    }

    pub fn is_met(&self) -> bool {
        matches!(self.outcome, Outcome::Met(_))
    }
}

/// Checks `host` against everything the installation described by `config`
/// needs, in the order a person would fix them.
pub fn run(host: &dyn Host, config: &Config) -> Vec<Finding> {
    let mut findings = vec![
        architecture(host),
        cpus(host),
        memory(host),
        systemd(host),
        cgroups(host),
        data_dir(host, &config.data_dir),
    ];
    findings.extend(commands(host));
    if config.unlock.provider == UnlockProvider::Tpm {
        findings.push(tpm(host));
    }
    findings
}

fn architecture(host: &dyn Host) -> Finding {
    let requirement = "64-bit x86 or ARM processor";
    let arch = host.arch();
    if ARCHITECTURES.contains(&arch.as_str()) {
        Finding::met(requirement, arch)
    } else {
        Finding::unmet(
            requirement,
            arch,
            "Lévrier is not built for this processor: use another machine.",
        )
    }
}

fn cpus(host: &dyn Host) -> Finding {
    let requirement = format!("{MIN_CPUS} processor cores");
    let cpus = host.cpus();
    if cpus >= MIN_CPUS {
        Finding::met(requirement, cpus.to_string())
    } else {
        Finding::unmet(
            requirement,
            cpus.to_string(),
            "Kubernetes does not run well on a single core: use another machine.",
        )
    }
}

fn memory(host: &dyn Host) -> Finding {
    let requirement = "2 GB of memory";
    let total = host
        .read(Path::new("/proc/meminfo"))
        .as_deref()
        .and_then(mem_total_kib);
    match total {
        Some(kib) if kib >= MIN_MEMORY_KIB => Finding::met(requirement, gigabytes(kib * 1024)),
        Some(kib) => Finding::unmet(
            requirement,
            gigabytes(kib * 1024),
            "Add memory, or use another machine.",
        ),
        None => Finding::unmet(
            requirement,
            "unknown: /proc/meminfo could not be read",
            "Run the check on the machine itself, not in a restricted sandbox.",
        ),
    }
}

/// The `MemTotal` line of `/proc/meminfo`, which is in kibibytes.
fn mem_total_kib(meminfo: &str) -> Option<u64> {
    meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn systemd(host: &dyn Host) -> Finding {
    let requirement = "systemd as the service manager";
    if host.is_dir(Path::new("/run/systemd/system")) {
        Finding::met(requirement, "running")
    } else {
        Finding::unmet(
            requirement,
            "not running",
            "Use a distribution that boots with systemd. A container or a WSL \
             session without systemd cannot host the installation.",
        )
    }
}

fn cgroups(host: &dyn Host) -> Finding {
    let requirement = "control groups v2";
    let Some(available) = host.read(Path::new("/sys/fs/cgroup/cgroup.controllers")) else {
        return Finding::unmet(
            requirement,
            "not mounted",
            "Boot with the unified hierarchy: add `systemd.unified_cgroup_hierarchy=1` \
             to the kernel command line, then restart.",
        );
    };
    let available: Vec<&str> = available.split_whitespace().collect();
    let missing: Vec<&str> = CGROUP_CONTROLLERS
        .into_iter()
        .filter(|controller| !available.contains(controller))
        .collect();
    if missing.is_empty() {
        Finding::met(requirement, CGROUP_CONTROLLERS.join(", "))
    } else {
        Finding::unmet(
            requirement,
            format!("without {}", missing.join(", ")),
            "Enable the missing controllers on the kernel command line, then restart. \
             On a Raspberry Pi: `cgroup_memory=1 cgroup_enable=memory`.",
        )
    }
}

fn data_dir(host: &dyn Host, dir: &Path) -> Finding {
    let requirement = "10 GB free for the data";
    if host.exists(dir) && !host.is_dir(dir) {
        return Finding::unmet(
            requirement,
            format!("{} is not a directory", dir.display()),
            "Choose another `data_dir`, or move that file away.",
        );
    }
    // The directory is created by the installation: until then, the space
    // that counts is the one of the closest directory above it.
    let Some(anchor) = dir.ancestors().find(|ancestor| host.exists(ancestor)) else {
        return Finding::unmet(
            requirement,
            format!("nothing exists above {}", dir.display()),
            "Choose a `data_dir` on a file system that is mounted.",
        );
    };
    if !host.is_dir(anchor) {
        return Finding::unmet(
            requirement,
            format!("{} is not a directory", anchor.display()),
            "Choose another `data_dir`.",
        );
    }
    let place = if anchor == dir {
        dir.display().to_string()
    } else {
        format!("{}, to be created in {}", dir.display(), anchor.display())
    };
    match host.free_bytes(anchor) {
        Some(free) if free >= MIN_FREE_BYTES => {
            Finding::met(requirement, format!("{} free for {place}", gigabytes(free)))
        }
        Some(free) => Finding::unmet(
            requirement,
            format!("{} free for {place}", gigabytes(free)),
            "Free some space, or choose a `data_dir` on a larger disk.",
        ),
        None => Finding::unmet(
            requirement,
            format!(
                "the free space of {} could not be measured",
                anchor.display()
            ),
            "Check that this path can be read by the user running the check.",
        ),
    }
}

fn commands(host: &dyn Host) -> Vec<Finding> {
    let family = host
        .read(Path::new("/etc/os-release"))
        .as_deref()
        .and_then(Family::of);
    COMMANDS
        .into_iter()
        .map(|(command, package)| {
            let requirement = format!("the `{command}` command");
            if host.has_command(command) {
                Finding::met(requirement, "found")
            } else {
                let fix = match family {
                    Some(family) => format!("Install it: `{} {package}`.", family.install()),
                    None => format!("Install the package that provides it, usually `{package}`."),
                };
                Finding::unmet(requirement, "not found", fix)
            }
        })
        .collect()
}

/// A family of distributions that share a package manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Debian,
    Fedora,
    Arch,
    Suse,
}

impl Family {
    /// Reads the family out of `/etc/os-release`: the distribution itself
    /// (`ID`), or failing that the ones it derives from (`ID_LIKE`).
    fn of(os_release: &str) -> Option<Self> {
        let value = |key: &str| {
            os_release
                .lines()
                .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
                .map(|value| value.trim().trim_matches(['"', '\'']))
                .unwrap_or_default()
        };
        value("ID")
            .split_whitespace()
            .chain(value("ID_LIKE").split_whitespace())
            .find_map(|id| match id {
                "debian" | "ubuntu" => Some(Self::Debian),
                "fedora" | "rhel" | "centos" => Some(Self::Fedora),
                "arch" => Some(Self::Arch),
                "suse" | "opensuse" => Some(Self::Suse),
                _ => None,
            })
    }

    fn install(self) -> &'static str {
        match self {
            Self::Debian => "sudo apt install",
            Self::Fedora => "sudo dnf install",
            Self::Arch => "sudo pacman -S",
            Self::Suse => "sudo zypper install",
        }
    }
}

fn tpm(host: &dyn Host) -> Finding {
    let requirement = "TPM 2.0, to unlock without anyone present";
    let fix = "Enable the TPM in the firmware (often named fTPM or PTT), or set \
               `provider = \"none\"` under `[unlock]`.";
    match host
        .read(Path::new("/sys/class/tpm/tpm0/tpm_version_major"))
        .as_deref()
        .map(str::trim)
    {
        Some("2") => Finding::met(requirement, "found"),
        Some(version) => Finding::unmet(requirement, format!("TPM {version} found"), fix),
        None => Finding::unmet(requirement, "no TPM found", fix),
    }
}

/// A size as a person reads it on a box: decimal gigabytes, one decimal.
fn gigabytes(bytes: u64) -> String {
    let tenths = bytes / 100_000_000;
    format!("{}.{} GB", tenths / 10, tenths % 10)
}

/// Writes the findings the way they are shown to a person.
pub fn report(findings: &[Finding]) -> String {
    let mut text = String::new();
    for finding in findings {
        match &finding.outcome {
            Outcome::Met(found) => {
                text.push_str(&format!("  ok       {} ({found})\n", finding.requirement));
            }
            Outcome::Unmet { found, fix } => {
                text.push_str(&format!("  MISSING  {} ({found})\n", finding.requirement));
                text.push_str(&format!("           {fix}\n"));
            }
        }
    }
    let unmet = findings.iter().filter(|finding| !finding.is_met()).count();
    text.push('\n');
    text.push_str(&match unmet {
        0 => "This machine has everything the installation needs.\n".to_owned(),
        1 => "1 requirement is not met. Nothing was changed on this machine.\n".to_owned(),
        n => format!("{n} requirements are not met. Nothing was changed on this machine.\n"),
    });
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fake::FakeHost;

    const GIB: u64 = 1024 * 1024 * 1024;

    /// A machine that meets every requirement, TPM included.
    fn ready() -> FakeHost {
        FakeHost {
            arch: "x86_64".to_owned(),
            cpus: 12,
            ..FakeHost::default()
        }
        .file(
            "/proc/meminfo",
            "MemTotal:       12139524 kB\nMemFree:  1 kB\n",
        )
        .file(
            "/sys/fs/cgroup/cgroup.controllers",
            "cpuset cpu io memory hugetlb pids rdma misc\n",
        )
        .file(
            "/etc/os-release",
            "NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\n",
        )
        .file("/sys/class/tpm/tpm0/tpm_version_major", "2\n")
        .dir("/")
        .dir("/run/systemd/system")
        .dir("/srv")
        .free("/srv", 400 * GIB)
        .command("curl")
        .command("sha256sum")
        .command("systemctl")
    }

    fn config(unlock: &str) -> Config {
        Config::parse(&format!(
            "data_dir = \"/srv/levrier\"\n[unlock]\nprovider = \"{unlock}\"\n"
        ))
        .unwrap()
    }

    /// The one finding that is not met, when there is exactly one.
    fn the_unmet(host: &FakeHost, config: &Config) -> (String, String, String) {
        let unmet: Vec<Finding> = run(host, config)
            .into_iter()
            .filter(|finding| !finding.is_met())
            .collect();
        assert_eq!(unmet.len(), 1, "{unmet:?}");
        let finding = unmet.into_iter().next().unwrap();
        match finding.outcome {
            Outcome::Unmet { found, fix } => (finding.requirement, found, fix),
            Outcome::Met(_) => unreachable!(),
        }
    }

    #[test]
    fn a_ready_machine_meets_everything() {
        let findings = run(&ready(), &config("tpm"));
        assert!(findings.iter().all(Finding::is_met), "{findings:?}");
        assert_eq!(findings.len(), 10);
    }

    #[test]
    fn the_tpm_is_only_asked_for_when_it_unlocks() {
        let host = ready().without_file("/sys/class/tpm/tpm0/tpm_version_major");
        let findings = run(&host, &config("none"));
        assert!(findings.iter().all(Finding::is_met), "{findings:?}");
        assert_eq!(findings.len(), 9);

        let (requirement, found, fix) = the_unmet(&host, &config("tpm"));
        assert!(requirement.contains("TPM 2.0"));
        assert_eq!(found, "no TPM found");
        assert!(fix.contains("firmware"));
    }

    #[test]
    fn an_old_tpm_is_not_enough() {
        let host = ready().file("/sys/class/tpm/tpm0/tpm_version_major", "1\n");
        let (_, found, _) = the_unmet(&host, &config("tpm"));
        assert_eq!(found, "TPM 1 found");
    }

    #[test]
    fn refuses_a_processor_it_is_not_built_for() {
        let host = FakeHost {
            arch: "riscv64".to_owned(),
            ..ready()
        };
        let (requirement, found, _) = the_unmet(&host, &config("none"));
        assert!(requirement.contains("processor"));
        assert_eq!(found, "riscv64");
    }

    #[test]
    fn accepts_arm() {
        let host = FakeHost {
            arch: "aarch64".to_owned(),
            ..ready()
        };
        assert!(run(&host, &config("none")).iter().all(Finding::is_met));
    }

    #[test]
    fn refuses_a_single_core() {
        let host = FakeHost { cpus: 1, ..ready() };
        let (requirement, found, _) = the_unmet(&host, &config("none"));
        assert_eq!(requirement, "2 processor cores");
        assert_eq!(found, "1");
    }

    #[test]
    fn refuses_too_little_memory() {
        let host = ready().file("/proc/meminfo", "MemTotal:        1000000 kB\n");
        let (requirement, found, _) = the_unmet(&host, &config("none"));
        assert_eq!(requirement, "2 GB of memory");
        assert_eq!(found, "1.0 GB");
    }

    #[test]
    fn accepts_a_machine_sold_with_two_gigabytes() {
        let host = ready().file("/proc/meminfo", "MemTotal:        1970000 kB\n");
        assert!(run(&host, &config("none")).iter().all(Finding::is_met));
    }

    #[test]
    fn says_when_memory_cannot_be_read() {
        let host = ready().without_file("/proc/meminfo");
        let (_, found, _) = the_unmet(&host, &config("none"));
        assert!(found.contains("/proc/meminfo"));
    }

    #[test]
    fn refuses_a_machine_without_systemd() {
        let host = ready().without_dir("/run/systemd/system");
        let (requirement, found, _) = the_unmet(&host, &config("none"));
        assert!(requirement.contains("systemd"));
        assert_eq!(found, "not running");
    }

    #[test]
    fn refuses_control_groups_v1() {
        let host = ready().without_file("/sys/fs/cgroup/cgroup.controllers");
        let (requirement, found, fix) = the_unmet(&host, &config("none"));
        assert_eq!(requirement, "control groups v2");
        assert_eq!(found, "not mounted");
        assert!(fix.contains("unified_cgroup_hierarchy"));
    }

    #[test]
    fn names_the_missing_controllers() {
        let host = ready().file("/sys/fs/cgroup/cgroup.controllers", "cpuset cpu io\n");
        let (_, found, fix) = the_unmet(&host, &config("none"));
        assert_eq!(found, "without memory, pids");
        assert!(fix.contains("cgroup_enable=memory"));
    }

    #[test]
    fn measures_the_space_where_the_data_directory_will_be_created() {
        let findings = run(&ready(), &config("none"));
        let found = findings
            .iter()
            .find_map(|finding| match &finding.outcome {
                Outcome::Met(found) if finding.requirement.contains("data") => Some(found),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            found,
            "429.4 GB free for /srv/levrier, to be created in /srv"
        );
    }

    #[test]
    fn measures_the_space_of_a_data_directory_that_exists() {
        let host = ready().dir("/srv/levrier").free("/srv/levrier", 50 * GIB);
        let findings = run(&host, &config("none"));
        assert!(findings.iter().any(|finding| {
            finding.outcome == Outcome::Met("53.6 GB free for /srv/levrier".to_owned())
        }));
    }

    #[test]
    fn refuses_a_disk_that_is_too_small() {
        let host = ready().free("/srv", 2 * GIB);
        let (requirement, found, fix) = the_unmet(&host, &config("none"));
        assert_eq!(requirement, "10 GB free for the data");
        assert!(found.starts_with("2.1 GB free"), "{found}");
        assert!(fix.contains("data_dir"));
    }

    #[test]
    fn refuses_a_data_directory_that_is_a_file() {
        let host = ready().file("/srv/levrier", "");
        let (_, found, _) = the_unmet(&host, &config("none"));
        assert_eq!(found, "/srv/levrier is not a directory");
    }

    #[test]
    fn refuses_a_data_directory_under_a_file() {
        let host = ready().without_dir("/srv").file("/srv", "");
        let (_, found, _) = the_unmet(&host, &config("none"));
        assert_eq!(found, "/srv is not a directory");
    }

    #[test]
    fn says_how_to_install_a_missing_command() {
        let host = ready().without_command("sha256sum");
        let (requirement, found, fix) = the_unmet(&host, &config("none"));
        assert_eq!(requirement, "the `sha256sum` command");
        assert_eq!(found, "not found");
        assert_eq!(fix, "Install it: `sudo apt install coreutils`.");
    }

    #[test]
    fn names_the_package_on_a_distribution_it_does_not_know() {
        let host = ready()
            .file("/etc/os-release", "ID=nixos\n")
            .without_command("curl");
        let (_, _, fix) = the_unmet(&host, &config("none"));
        assert_eq!(fix, "Install the package that provides it, usually `curl`.");
    }

    #[test]
    fn recognises_the_families_of_distributions() {
        assert_eq!(Family::of("ID=debian\n"), Some(Family::Debian));
        assert_eq!(
            Family::of("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n"),
            Some(Family::Debian)
        );
        assert_eq!(
            Family::of("ID=\"rocky\"\nID_LIKE=\"rhel centos fedora\"\n"),
            Some(Family::Fedora)
        );
        assert_eq!(Family::of("ID=arch\n"), Some(Family::Arch));
        assert_eq!(
            Family::of("ID=\"opensuse-leap\"\nID_LIKE=\"suse opensuse\"\n"),
            Some(Family::Suse)
        );
        assert_eq!(Family::of("ID=alpine\n"), None);
        assert_eq!(Family::of("VERSION_ID=13\n"), None);
    }

    #[test]
    fn the_report_lists_what_is_missing_and_how_to_get_it() {
        let host = ready().without_command("curl");
        let text = report(&run(&host, &config("none")));
        assert!(
            text.contains("  ok       2 processor cores (12)\n"),
            "{text}"
        );
        assert!(text.contains(
            "  MISSING  the `curl` command (not found)\n           Install it: `sudo apt install curl`.\n"
        ));
        assert!(
            text.ends_with("\n1 requirement is not met. Nothing was changed on this machine.\n")
        );
    }

    #[test]
    fn the_report_says_when_everything_is_there() {
        let text = report(&run(&ready(), &config("tpm")));
        assert!(!text.contains("MISSING"));
        assert!(text.ends_with("\nThis machine has everything the installation needs.\n"));
    }

    #[test]
    fn the_report_counts_several_missing_requirements() {
        let host = ready().without_command("curl").without_command("systemctl");
        let text = report(&run(&host, &config("none")));
        assert!(text.contains("2 requirements are not met."));
    }
}
