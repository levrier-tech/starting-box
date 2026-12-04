# Design

What starting-box is meant to be. This is a design, written before the code:
nothing below exists yet unless the README says so.

## What it is for

Lévrier can be hosted by anyone, on their own machine, at no cost.
starting-box is how: it holds

- **the installer**, one command that sets a machine up, and
- **the distribution**, the definition of everything that then runs on it.

Lévrier's own server is installed with it too. The path offered to everyone is
the one used in production, so it cannot quietly stop working.

## What an installation looks like

A single machine running Linux, with a small Kubernetes (k3s, one node) that
runs every service: the account service, the identity server, the tools, and
what keeps them reachable, backed up and observable.

The machine keeps itself up to date: it reads the version of the distribution
it follows and applies what changed. Nothing pushes to it and it opens no
inbound port for that.

## The installer

### A configuration file first, questions on top

Everything the installer decides is written in one configuration file. The
interactive mode asks only for what the file does not say yet, then writes it.
A file prepared beforehand, by a person or by an agent, makes the installer
ask nothing.

### Safe to run again

Applying the configuration can be repeated. Each step first looks at what is
already in place and leaves it alone. Running the installer on a machine that
is already set up changes nothing; running it after editing the file applies
the difference.

### Prerequisites are checked, not installed

The installer lists what is missing on the host, says how to get it, and
stops. It does not pick a package manager on behalf of the machine's owner.
The aim is to need almost nothing on the host: k3s is a single binary, and
everything else runs inside the cluster.

The installer itself is one static binary per processor, the same file for
every Linux.

### Where the data goes is a question

All data lives under one directory, chosen at installation, so that it can sit
on a dedicated disk or partition.

### Interchangeable providers

Each concern has one interface and, at first, one provider. Others come later,
without changing the services.

| Concern           | First provider                          |
| ----------------- | --------------------------------------- |
| Secrets           | OpenBao                                 |
| Unattended unlock | The machine's TPM                       |
| Public access     | Cloudflare Tunnel                       |
| Backups           | restic, to a destination of your choice |

A provider that needs nothing else running, starting with secrets, is the
first alternative to add: asking someone at home to run a secrets manager is a
lot.

## Principles for what runs

- **Small and fast.** One small service written for the job, on SQLite,
  rather than a large one that needs a database server.
- **Secure by default.** No inbound port. Every service starts with no network
  access and no privilege, and is given only what it needs. Images are pinned
  by digest.
- **Restarts alone.** After a power cut the machine boots and serves again
  with nobody in front of it.
- **Recoverable.** Backups are encrypted before they leave the machine, and a
  restore is something the installer can do, not a document to follow.

## Lévrier's own tools, and compatibility

Lévrier has its own tools, such as Towel, the app for a person's devices. It
also speaks the protocols of apps people already use (KDE Connect, Mozilla
accounts and Firefox Sync, gPodder…), so those keep working, sometimes with
fewer features. Lévrier's server does the translation; its own tools speak only
Lévrier's protocols.

Every tool signs in with brig·id, and with nothing else: no password, no
passkey of Lévrier's own. Signing in with brig·id unlocks what the tool needs.

- [Devices](devices.md): Towel, KDE Connect compatibility, actions from other
  services.
- [Browsers](browsers.md): Firefox Sync compatibility, profiles per identity
  or containers, open tabs on via, links sent from a phone.

### What the tools share

Each tool keeps its own data, in its own form. Underneath, they are meant to
share, per account:

- one list of devices, with the apps on each and the identity each belongs to;
- the keys handed by brig·id, per identity and for the group of identities;
- messages kept until the device they are for comes back;
- one way to wake a device up;
- one place to see it all: via.

How far this goes is still to be designed, with the first two tools.

## Order of work

1. Make one reference machine run, with every step scripted here from the
   first day and that machine's choices written in its configuration file.
2. Replay the whole installation on a blank machine, in CI.
3. Only then: the interactive mode, the other providers, and the command on
   the website.

## Repository layout (as it will grow)

```
installer/        The installer
infrastructure/   Public access, gateway, secrets, backups, telemetry
apps/             One folder per service
docs/             This file, and the guides
```
