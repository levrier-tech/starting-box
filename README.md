# starting-box

Install and run [Lévrier](https://levrier.tech) on your own machine.

Lévrier is free software: anyone can host it, at no cost. This repository is
how. It will hold the installer, one command that sets a machine up, and the
definition of everything that then runs on it.

**It is in the making: there is nothing to install yet.** The
[design](docs/design.md) says where it is going.

## What exists

The installer has two commands. See [Configuration](docs/configuration.md).

- `check` says whether a machine has what the installation needs, and changes
  nothing on it.
- `apply` installs k3s, the small Kubernetes that the services will run in,
  and Flux, which will keep them up to date. No service of Lévrier is
  installed yet.

```sh
cd installer
cargo run -- check --config ../docs/examples/config.toml
```

[via](apps/via/README.md), the service where people sign in and find their
identities, signs someone in with a brig·id server and lists the identities
they chose to show. It is not deployed anywhere yet.

## Releases

A tag `vX.Y.Z` publishes the installer as one static binary per processor
(`starting-box-x86_64-linux`, `starting-box-aarch64-linux`), which runs on any
Linux, and a `SHA256SUMS` file. The same files are built, and run on a set of
distributions, for every pull request.

No release has been published yet.

## Working on it

The installer is a Rust program in `installer/`, and each service one in
`apps/`; the toolchain is pinned in `rust-toolchain.toml`.

```sh
cd installer
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The same three commands apply in `apps/via`.

## Licence

[AGPL-3.0-or-later](LICENSE).
