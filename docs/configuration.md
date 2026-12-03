# Configuration

Everything the installer decides about a machine is written in one file, read
from `/etc/starting-box/config.toml` unless `--config` says otherwise. An
[example](examples/config.toml) is kept next to this page.

Only the settings that some step already reads exist. A key the installer does
not know is refused, so that a typo never leaves a setting at its default
without a word.

| Key               | Required | Values             | What it decides                                                                 |
| ----------------- | -------- | ------------------ | ------------------------------------------------------------------------------- |
| `data_dir`        | yes      | an absolute path   | The one directory under which all data lives. It can sit on a dedicated disk.   |
| `unlock.provider` | no       | `"none"`, `"tpm"`  | How the machine gets its keys back after a restart with nobody present. Default: `"none"`. |

## Checking a machine

```sh
starting-box check --config config.toml
```

`check` says whether the machine has what the installation needs, and changes
nothing. For each requirement that is not met it says what it found and what
to do. The installer never installs a package on the host: getting what is
missing is left to the owner of the machine.

What it looks at:

- a 64-bit x86 or ARM processor with 2 cores, and 2 GB of memory: what k3s asks
  of a server. A floor, not a recommendation;
- systemd, and control groups v2 with the `cpu`, `cpuset`, `memory` and `pids`
  controllers;
- 10 GB free where `data_dir` is, or will be created;
- the `curl`, `sha256sum` and `systemctl` commands;
- a TPM 2.0, when `unlock.provider` is `"tpm"`.

It exits with 0 when everything is there, 1 when a requirement is not met, and
2 when the command line or the configuration cannot be understood.

## Applying it

```sh
sudo starting-box apply --config config.toml
```

`apply` puts in place what the configuration describes, one step at a time,
and says what each step does. It runs the checks first: on a machine that
lacks something it changes nothing.

Each step looks at what is already there. Running `apply` again changes
nothing; running it after editing the file changes only what differs; and
after a step failed, or the run was interrupted, the next run takes it up
where it stopped.

For now it installs [k3s](https://k3s.io), the small Kubernetes that the
services run in, and [Flux](https://fluxcd.io), which will read a repository
and apply what changes there. No service yet, and nothing for Flux to read:

| What                         | Where                             |
| ---------------------------- | --------------------------------- |
| The data directory           | `data_dir`                        |
| k3s `v1.37.3+k3s1`           | `/usr/local/bin/k3s`              |
| Its configuration            | `/etc/rancher/k3s/config.yaml`    |
| Its service, started at boot | `/etc/systemd/system/k3s.service` |
| Flux `v2.10.1`               | The `flux-system` namespace       |
| The installer's own notes    | `/var/lib/starting-box/`          |

k3s and the manifest of Flux are downloaded from their releases on GitHub, and
installed only if they are, bit for bit, the files this version of the
installer expects. The two files k3s is given are written whole each time:
change `config.toml`, not them.

Of Flux, four controllers run: the ones that read a repository, apply it,
install charts and send alerts. Each image is pinned by its digest. What the
cluster was given is kept in `/var/lib/starting-box/flux.yaml`.

### Where the data is

| Under `data_dir` | What                                              |
| ---------------- | ------------------------------------------------- |
| `k3s/`           | The state of the cluster, and its images          |
| `volumes/`       | What each service keeps, one directory per volume |

What the cluster stores as secrets is encrypted on the disk. Outside
`data_dir`, k3s only keeps what it can rebuild: the files of running
containers, in `/var/lib/kubelet`, `/var/lib/cni` and `/run/k3s`.

`k3s kubectl` works as it is. `k3s secrets-encrypt` has to be told where the
data is: `k3s secrets-encrypt status --data-dir <data_dir>/k3s`.

### What listens on the network

k3s is installed without its proxy and its load balancer: nothing listens on
ports 80 and 443. It opens three ports on every address of the machine, which
only the machine itself needs to reach:

| Port      | What                                               |
| --------- | -------------------------------------------------- |
| 6443/tcp  | The API of the cluster, which asks for credentials |
| 10250/tcp | The agent that runs the containers, which does too |
| 8472/udp  | The network between containers                     |

`apply` does not configure a firewall. On a machine that is reachable from a
network you do not trust, close these three ports to it.

### How it ends

`apply` exits with 0 when everything is in place, 1 when the machine lacks
something, 2 when the command line or the configuration cannot be understood
or when it is not run as root, and 3 when a step failed. What the steps before
it put in place stays.
