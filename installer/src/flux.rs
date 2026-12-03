//! Flux: what lets an installation keep itself up to date.
//!
//! Its controllers run in the cluster, read a git repository and apply what
//! changed there. They are installed from the manifest of a release, checked
//! against the checksum written here. The controllers this distribution has
//! no use for are left out, and each image is pinned by its digest.

use std::collections::BTreeMap;
use std::path::Path;

use crate::apply::Step;
use crate::fetch;
use crate::k3s;
use crate::machine::Machine;

/// The release installed. Moving to another one is changing this, the
/// checksum of its `install.yaml`, and the tag and digest of each controller
/// below, as that manifest and the registry give them.
pub const VERSION: &str = "v2.10.1";
const MANIFEST_URL: &str = "https://github.com/fluxcd/flux2/releases/download/v2.10.1/install.yaml";
const MANIFEST_SHA256: &str = "4db2fb9ce179622327d3a9a36a765bbfc0329fd50690e8d37da7dd0918b09392";

const NAMESPACE: &str = "flux-system";
const REGISTRY: &str = "ghcr.io/fluxcd";

struct Controller {
    name: &'static str,
    tag: &'static str,
    /// The digest of the image index, which covers every processor.
    digest: &'static str,
}

impl Controller {
    /// The image as the release names it.
    fn released(&self) -> String {
        format!("{REGISTRY}/{}:{}", self.name, self.tag)
    }

    /// The same image, which can no longer change under its name.
    fn pinned(&self) -> String {
        format!("{}@{}", self.released(), self.digest)
    }
}

/// What reads the repository, applies it, installs charts and sends alerts.
/// The release also carries controllers that follow image registries and
/// write to git: nothing here uses them.
const CONTROLLERS: [Controller; 4] = [
    Controller {
        name: "helm-controller",
        tag: "v1.7.2",
        digest: "sha256:cc944eff709767f9a4d22de6b52dfa330f872962465868ed7787320b056b84f8",
    },
    Controller {
        name: "kustomize-controller",
        tag: "v1.10.2",
        digest: "sha256:e122808057ef0f6a3cb7fbd8e256b5a528d8a59f41d237f2d6664f54481c26d9",
    },
    Controller {
        name: "notification-controller",
        tag: "v1.10.1",
        digest: "sha256:229b0685768aec0adf7f0d9536890c93bcffc06b17336e1c1fdd4372c4c27dca",
    },
    Controller {
        name: "source-controller",
        tag: "v1.10.2",
        digest: "sha256:1405a9e460833df9aff920664243c0df271f42be05e0bf38db31d2b7e9ebbaab",
    },
];

/// The label by which the manifest says which controller an object belongs
/// to. An object without it is shared by all of them.
const COMPONENT: &str = "    app.kubernetes.io/component: ";

/// What was last given to the cluster, kept for whoever wants to read it.
const APPLIED: &str = "/var/lib/starting-box/flux.yaml";
const DOWNLOAD: &str = "/var/lib/starting-box/.flux.yaml.download";

/// How long a controller may take to run: its image is pulled first.
const ROLLOUT_TIMEOUT: &str = "--timeout=300s";

/// The steps that put Flux in place in a cluster that runs.
pub fn steps() -> Vec<Box<dyn Step>> {
    vec![Box::new(Controllers)]
}

/// What the cluster is given: the manifest of the release, without the
/// controllers left out, and with each image pinned.
fn select(manifest: &str) -> Result<String, String> {
    let mut kept = Vec::new();
    let mut pinned = BTreeMap::new();
    for object in manifest.split("\n---\n") {
        let component = object.lines().find_map(|line| line.strip_prefix(COMPONENT));
        let Some(component) = component else {
            kept.push(object.to_owned());
            continue;
        };
        let Some(controller) = CONTROLLERS.iter().find(|one| one.name == component) else {
            continue;
        };
        let released = format!("image: {}\n", controller.released());
        *pinned.entry(controller.name).or_insert(0) += object.matches(&released).count();
        kept.push(object.replace(&released, &format!("image: {}\n", controller.pinned())));
    }
    // A manifest that does not name exactly the images written here is not
    // the one this installer was written for: better stop than run something
    // that is not pinned.
    for controller in &CONTROLLERS {
        if pinned.get(controller.name) != Some(&1) {
            return Err(format!(
                "the manifest of Flux {VERSION} does not run {} once, as expected",
                controller.released()
            ));
        }
    }
    Ok(kept.join("\n---\n"))
}

/// A controller as the cluster runs it.
struct Running {
    image: String,
    /// Whether a container of that very image answers.
    ready: bool,
}

/// The controllers the cluster runs, by name.
fn running(machine: &dyn Machine) -> Result<BTreeMap<String, Running>, String> {
    let listed = k3s::kubectl(
        machine,
        &[
            "get",
            "deployments",
            "--namespace",
            NAMESPACE,
            "--output",
            "jsonpath={range .items[*]}{.metadata.name}{\"\\t\"}\
             {.spec.template.spec.containers[0].image}{\"\\t\"}\
             {.status.updatedReplicas}{\"\\t\"}{.status.availableReplicas}{\"\\n\"}{end}",
        ],
    )?
    .success()
    .map_err(|reason| format!("cannot ask the cluster what it runs: {reason}"))?;
    Ok(listed
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let name = fields.next()?.to_owned();
            let image = fields.next()?.to_owned();
            // A count the cluster does not print is zero.
            let mut at_least_one = || {
                fields
                    .next()
                    .is_some_and(|count| count.parse::<u32>().is_ok_and(|count| count > 0))
            };
            let updated = at_least_one();
            let available = at_least_one();
            Some((
                name,
                Running {
                    image,
                    ready: updated && available,
                },
            ))
        })
        .collect())
}

/// The controllers of this release, running.
struct Controllers;

impl Step for Controllers {
    fn name(&self) -> String {
        format!("Flux {VERSION} running in the cluster")
    }

    fn pending(&self, machine: &dyn Machine) -> Result<Option<String>, String> {
        let running = running(machine)?;
        if CONTROLLERS
            .iter()
            .all(|one| !running.contains_key(one.name))
        {
            return Ok(Some("not installed".to_owned()));
        }
        for controller in &CONTROLLERS {
            match running.get(controller.name) {
                None => return Ok(Some(format!("{} is missing", controller.name))),
                Some(found) if found.image != controller.pinned() => {
                    return Ok(Some("another version is installed".to_owned()));
                }
                Some(found) if !found.ready => {
                    return Ok(Some(format!("{} is not running", controller.name)));
                }
                Some(_) => {}
            }
        }
        Ok(None)
    }

    fn apply(&self, machine: &dyn Machine) -> Result<(), String> {
        let applied = Path::new(APPLIED);
        let download = Path::new(DOWNLOAD);
        machine.create_dir(applied.parent().unwrap_or(Path::new("/")))?;
        fetch::verified(machine, MANIFEST_URL, MANIFEST_SHA256, download)?;
        let selected = machine
            .read(download)
            .ok_or_else(|| format!("cannot read {DOWNLOAD}"))
            .and_then(|manifest| select(&manifest));
        machine.remove(download)?;
        machine.write(applied, &selected?, 0o644)?;

        let say_more = format!("`k3s kubectl --namespace {NAMESPACE} get pods` says more.");
        // The cluster owns nothing in these objects that the release does
        // not decide: where they differ, the release wins.
        k3s::kubectl(
            machine,
            &[
                "apply",
                "--server-side",
                "--force-conflicts",
                "--filename",
                APPLIED,
            ],
        )?
        .success()
        .map_err(|reason| format!("the cluster refused {APPLIED}: {reason}"))?;
        for controller in &CONTROLLERS {
            k3s::kubectl(
                machine,
                &[
                    "rollout",
                    "status",
                    &format!("deployment/{}", controller.name),
                    "--namespace",
                    NAMESPACE,
                    ROLLOUT_TIMEOUT,
                ],
            )?
            .success()
            .map_err(|reason| {
                format!("{} does not start: {reason}. {say_more}", controller.name)
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apply::{self, Summary};
    use crate::host::Host;
    use crate::machine::fake::{FakeMachine, error, ok};

    const K3S: &str = "/usr/local/bin/k3s";

    /// An object of the manifest, as the release writes them.
    fn object(kind: &str, name: &str, component: Option<&str>, rest: &str) -> String {
        let component = component.map_or(String::new(), |component| {
            format!("    app.kubernetes.io/component: {component}\n")
        });
        format!(
            "apiVersion: v1\nkind: {kind}\nmetadata:\n  labels:\n{component}    \
             app.kubernetes.io/part-of: flux\n  name: {name}\n{rest}"
        )
    }

    fn deployment(name: &str, image: &str) -> String {
        let rest = format!(
            "spec:\n  template:\n    metadata:\n      labels:\n        \
             app.kubernetes.io/component: {name}\n    spec:\n      containers:\n      \
             - args:\n        - --watch-all-namespaces\n        image: {image}\n        \
             name: manager\n"
        );
        object("Deployment", name, Some(name), &rest)
    }

    /// A manifest shaped like the one of the release: shared objects, the
    /// four controllers installed, and two that are not.
    fn manifest() -> String {
        let mut objects = vec![
            object("Namespace", "flux-system", None, ""),
            object(
                "CustomResourceDefinition",
                "gitrepositories",
                Some("source-controller"),
                "",
            ),
            object(
                "CustomResourceDefinition",
                "imagepolicies",
                Some("image-reflector-controller"),
                "",
            ),
            object(
                "ServiceAccount",
                "source-watcher",
                Some("source-watcher"),
                "",
            ),
            object("ClusterRole", "crd-controller", None, ""),
        ];
        for controller in &CONTROLLERS {
            objects.push(deployment(controller.name, &controller.released()));
        }
        objects.push(deployment(
            "image-reflector-controller",
            "ghcr.io/fluxcd/image-reflector-controller:v1.3.1",
        ));
        objects.push(deployment(
            "source-watcher",
            "ghcr.io/fluxcd/source-watcher:v2.3.1",
        ));
        objects.push(object(
            "NetworkPolicy",
            "allow-egress",
            None,
            "spec:\n  podSelector: {}\n",
        ));
        objects.join("\n---\n")
    }

    /// The value that follows `name` on a command line.
    fn option<'a>(arguments: &[&'a str], name: &str) -> &'a str {
        let at = arguments
            .iter()
            .position(|argument| *argument == name)
            .unwrap();
        arguments[at + 1]
    }

    /// A machine whose cluster runs and has nothing in it. What the made-up
    /// cluster runs is kept in `/fake/deployments`, as the installer asks
    /// for it.
    fn cluster() -> FakeMachine {
        FakeMachine {
            root: true,
            arch: "x86_64".to_owned(),
            ..FakeMachine::default()
        }
        .program("curl", |machine, arguments| {
            let served = machine
                .content("/fake/served-instead")
                .unwrap_or_else(manifest);
            machine.put(option(arguments, "--output"), &served);
            ok("")
        })
        .program("sha256sum", |machine, arguments| {
            let checksum = if machine.content(arguments[0]) == Some(manifest()) {
                MANIFEST_SHA256
            } else {
                "0000000000000000000000000000000000000000000000000000000000000000"
            };
            ok(&format!("{checksum}  {}\n", arguments[0]))
        })
        .program(K3S, |machine, arguments| match arguments {
            ["kubectl", "get", "deployments", ..] => {
                ok(&machine.content("/fake/deployments").unwrap_or_default())
            }
            ["kubectl", "apply", ..] => {
                if machine.content("/fake/refuses").is_some() {
                    return error("error: the server could not find the requested resource");
                }
                let applied = machine.content(option(arguments, "--filename")).unwrap();
                let available = u8::from(machine.content("/fake/stuck").is_none());
                let mut deployments = String::new();
                for image in applied
                    .lines()
                    .filter_map(|line| line.trim().strip_prefix("image: "))
                {
                    let name = image.rsplit('/').next().unwrap().split(':').next().unwrap();
                    deployments.push_str(&format!("{name}\t{image}\t1\t{available}\n"));
                }
                machine.put("/fake/deployments", &deployments);
                ok("")
            }
            ["kubectl", "rollout", "status", ..] => {
                if machine.content("/fake/stuck").is_some() {
                    error("error: timed out waiting for the condition")
                } else {
                    ok("deployment successfully rolled out\n")
                }
            }
            _ => error("unknown command"),
        })
    }

    fn apply(machine: &FakeMachine) -> Result<Summary, String> {
        apply::run(machine, &steps(), &mut |_| {})
    }

    #[test]
    fn only_the_controllers_installed_are_kept_and_their_images_are_pinned() {
        let selected = select(&manifest()).unwrap();
        for kept in [
            "name: flux-system",
            "name: gitrepositories",
            "name: crd-controller",
            "name: allow-egress",
            "image: ghcr.io/fluxcd/source-controller:v1.10.2@sha256:1405a9e460833df9aff920664243c0df271f42be05e0bf38db31d2b7e9ebbaab\n",
            "image: ghcr.io/fluxcd/helm-controller:v1.7.2@sha256:",
            "image: ghcr.io/fluxcd/kustomize-controller:v1.10.2@sha256:",
            "image: ghcr.io/fluxcd/notification-controller:v1.10.1@sha256:",
        ] {
            assert!(
                selected.contains(kept),
                "{kept} is missing from:\n{selected}"
            );
        }
        for left_out in [
            "imagepolicies",
            "image-reflector-controller",
            "source-watcher",
        ] {
            assert!(
                !selected.contains(left_out),
                "{left_out} is still in:\n{selected}"
            );
        }
        // Every image left is pinned.
        assert_eq!(selected.matches("image: ").count(), 4);
        assert_eq!(selected.matches("@sha256:").count(), 4);
        assert_eq!(selected.split("\n---\n").count(), 8);
    }

    #[test]
    fn a_manifest_with_other_images_than_expected_is_refused() {
        let other = manifest().replace("source-controller:v1.10.2", "source-controller:v1.10.3");
        assert_eq!(
            select(&other),
            Err("the manifest of Flux v2.10.1 does not run \
                 ghcr.io/fluxcd/source-controller:v1.10.2 once, as expected"
                .to_owned())
        );
    }

    #[test]
    fn a_cluster_gets_flux_and_a_second_run_changes_nothing() {
        let machine = cluster();
        assert_eq!(
            apply(&machine),
            Ok(Summary {
                done: 1,
                in_place: 0
            })
        );
        assert_eq!(machine.ran("curl").len(), 1);
        assert!(machine.ran("curl")[0].ends_with(
            "--output /var/lib/starting-box/.flux.yaml.download \
             https://github.com/fluxcd/flux2/releases/download/v2.10.1/install.yaml"
        ));
        assert_eq!(
            machine.ran("/usr/local/bin/k3s kubectl apply"),
            [
                "/usr/local/bin/k3s kubectl apply --server-side --force-conflicts \
              --filename /var/lib/starting-box/flux.yaml"
            ]
        );
        assert_eq!(
            machine
                .ran("/usr/local/bin/k3s kubectl rollout status")
                .len(),
            4
        );
        // What the cluster was given is kept, the download is not.
        assert_eq!(machine.content(APPLIED), Some(select(&manifest()).unwrap()));
        assert!(!machine.exists(Path::new(DOWNLOAD)));

        machine.ran.borrow_mut().clear();
        assert_eq!(
            apply(&machine),
            Ok(Summary {
                done: 0,
                in_place: 1
            })
        );
        assert_eq!(machine.ran("curl"), Vec::<String>::new());
        assert_eq!(
            machine.ran("/usr/local/bin/k3s kubectl apply"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_download_that_is_not_the_release_is_not_given_to_the_cluster() {
        let machine = cluster();
        machine.put("/fake/served-instead", "kind: Something\n");
        let error = apply(&machine).unwrap_err();
        assert!(error.contains("is not the file expected"), "{error}");
        assert!(!machine.exists(Path::new(DOWNLOAD)));
        assert!(!machine.exists(Path::new(APPLIED)));
        assert_eq!(
            machine.ran("/usr/local/bin/k3s kubectl apply"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn another_version_is_replaced() {
        let machine = cluster();
        machine.put(
            "/fake/deployments",
            "helm-controller\tghcr.io/fluxcd/helm-controller:v1.6.0\t1\t1\n\
             kustomize-controller\tghcr.io/fluxcd/kustomize-controller:v1.9.0\t1\t1\n\
             notification-controller\tghcr.io/fluxcd/notification-controller:v1.9.0\t1\t1\n\
             source-controller\tghcr.io/fluxcd/source-controller:v1.9.0\t1\t1\n",
        );
        assert_eq!(
            Controllers.pending(&machine),
            Ok(Some("another version is installed".to_owned()))
        );
        assert_eq!(
            apply(&machine),
            Ok(Summary {
                done: 1,
                in_place: 0
            })
        );
        assert_eq!(Controllers.pending(&machine), Ok(None));
    }

    #[test]
    fn a_controller_that_is_missing_or_does_not_answer_is_seen() {
        let machine = cluster();
        apply(&machine).unwrap();
        let all = machine.content("/fake/deployments").unwrap();

        let without_one = all.split_once('\n').unwrap().1;
        machine.put("/fake/deployments", without_one);
        assert_eq!(
            Controllers.pending(&machine),
            Ok(Some("helm-controller is missing".to_owned()))
        );

        // The cluster prints nothing for a count that is zero.
        let pinned = CONTROLLERS[3].pinned();
        let stopped = all.replace(&format!("{pinned}\t1\t1"), &format!("{pinned}\t1\t"));
        assert_ne!(stopped, all);
        machine.put("/fake/deployments", &stopped);
        assert_eq!(
            Controllers.pending(&machine),
            Ok(Some("source-controller is not running".to_owned()))
        );
    }

    #[test]
    fn a_controller_that_does_not_start_is_an_error_that_says_where_to_look() {
        let machine = cluster();
        machine.put("/fake/stuck", "");
        let error = apply(&machine).unwrap_err();
        assert!(error.contains("helm-controller does not start"), "{error}");
        assert!(error.contains("timed out waiting"), "{error}");
        assert!(
            error.contains("k3s kubectl --namespace flux-system get pods"),
            "{error}"
        );
    }

    #[test]
    fn a_cluster_that_refuses_the_manifest_is_an_error() {
        let machine = cluster();
        machine.put("/fake/refuses", "");
        let error = apply(&machine).unwrap_err();
        assert!(
            error.contains("the cluster refused /var/lib/starting-box/flux.yaml"),
            "{error}"
        );
    }

    #[test]
    fn a_cluster_that_does_not_answer_is_an_error() {
        let machine = cluster().program(K3S, |_, _| {
            error("The connection to the server was refused")
        });
        let error = apply(&machine).unwrap_err();
        assert!(
            error.contains("cannot ask the cluster what it runs"),
            "{error}"
        );
    }
}
