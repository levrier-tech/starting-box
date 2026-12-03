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
