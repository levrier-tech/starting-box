# AGENTS.md — Lévrier Tech `starting-box`

This repository is the **public distribution** of Lévrier: the installer, and
the definition of everything that runs on a machine that hosts Lévrier. It
inherits the
[canonical organization rules](https://github.com/levrier-tech/kennel/blob/main/AGENTS.md);
only what is specific to this repository is written here.

Read [docs/design.md](docs/design.md) first.

## Rules

- **Nothing specific to one machine.** No host name, address, account or
  setting of a particular installation: those belong to that installation's
  own configuration, which is not here.
- **This repository is public.** No secret value, and nothing copied from a
  private repository.
- **Nothing may read as working until it is.** The README says what exists.
  No installation command is documented, here or on the website, before it has
  been replayed on a blank machine.
- **The installer checks prerequisites and stops; it never installs a package
  on the host.**
- **Every step is safe to run again**: look at what is in place first, change
  only the difference.
- **Pin everything**: images by digest, charts and GitHub Actions by version
  and digest.

## Commit scopes

See `scopes.json`: `installer`, `infra`, `apps`, `backup`, `telemetry`, `ci`,
`deps`, `ai`, `docs`.
