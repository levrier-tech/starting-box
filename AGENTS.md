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
- **Nothing is compiled on the machine being installed.** The installer is
  released as one static binary per processor, which runs on every Linux; a
  guide never asks for a build toolchain. Keep the installer free of anything
  that would link a library of the system.
- **A release is a tag `vX.Y.Z`, pushed by a maintainer**, never by an agent:
  like merging, it is a human decision. The tag must be the version in
  `installer/Cargo.toml`.
- **A service's pages are written for the person in front of them**, in
  every language of its `i18n.rs`: what they can do there, never how the
  service is built. A page loads nothing from another site.
- **Every step is safe to run again**: look at what is in place first, change
  only the difference.
- **Pin everything**: images by digest, charts and GitHub Actions by version
  and digest.

## Commit scopes

See `scopes.json`: `installer`, `infra`, `apps`, `backup`, `telemetry`, `ci`,
`deps`, `ai`, `docs`.
