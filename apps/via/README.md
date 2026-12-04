# via

Where people sign in to Lévrier and find their identities.

Someone opens via, is sent to their [brig·id](https://brig.id) server to sign
in, and comes back to the list of the identities they chose to show: for each
one its name and its colour. That is all it does today. The tools of Lévrier
will hang from that list.

**It is not deployed anywhere yet.**

## What it asks of a brig·id server

via signs people in with OpenID Connect, as the
[brig·id protocol](https://github.com/brig-id/spec/blob/main/protocol.md)
defines it, and asks to be a _multi-identity service_: one that sees several
identities of a person together.

- A server that grants it lists the identities the person ticked, each with
  its name, icon and colour.
- A server that does not answers with one identity, and says nothing of its
  name. via still works, and shows that one identity.

via asks for no attribute: no name, no e-mail address.

A brig·id server can know via in two ways.

**It describes itself.** via publishes a document at
`/oauth-client-metadata.json`; the address of that document is its identifier
on every server, and it proves who it is with a key of its own, whose public
half it publishes at `/jwks.json`. Nothing is shared with any server, so
people of any brig·id server that allows it can sign in. The address must be
reachable from the internet, over https, and **never change**: the identifiers
via receives for each person are derived from it.

**It is registered.** The administrator of one server adds via there, with
`<VIA_PUBLIC_URL>/callback` as its redirect address, marks it as a
multi-identity service, and gets an identifier and a secret for it. For a
server of your own, and for development: a server does not read a document
from `localhost`.

## Configuration

via reads its configuration from the environment. A secret is never given as
a value: the variable names the file that holds it.

| Variable                 | Required                   | What it is                                                                 |
| ------------------------ | -------------------------- | -------------------------------------------------------------------------- |
| `VIA_PUBLIC_URL`         | yes                        | The address people reach via at, without a path: `https://via.example.org` |
| `VIA_ISSUER`             | yes                        | The brig·id server people sign in with, as it names itself                 |
| `VIA_DATA_DIR`           | yes (`/data` in the image) | The directory of the database, one SQLite file                             |
| `VIA_LISTEN`             | no                         | Where via listens. Default: `0.0.0.0:8080`                                 |
| `VIA_SIGNING_KEY_FILE`   | to describe itself         | An Ed25519 private key, in PEM (PKCS #8)                                   |
| `VIA_CLIENT_ID`          | when registered            | The identifier the server gave                                             |
| `VIA_CLIENT_SECRET_FILE` | when registered            | The secret the server gave                                                 |

Set either `VIA_SIGNING_KEY_FILE`, or `VIA_CLIENT_ID` and
`VIA_CLIENT_SECRET_FILE`. `http` is accepted for `localhost` only.

A key for `VIA_SIGNING_KEY_FILE`:

```sh
openssl genpkey -algorithm ed25519 -out via-signing-key.pem
```

## Running it in a cluster

`deploy/` holds what runs via in Kubernetes, in a namespace named `via`: the
program from its published image, a volume for the database, and network
rules. An installation adds two objects to that namespace, which hold what is
its own:

| Object                     | Key               | What it is                                         |
| -------------------------- | ----------------- | -------------------------------------------------- |
| ConfigMap `via`            | `public-url`      | `VIA_PUBLIC_URL`                                   |
|                            | `issuer`          | `VIA_ISSUER`                                       |
| Secret `via-signing-key`   | `signing-key.pem` | The key via proves who it is with                  |

via waits for both before it starts.

```sh
kubectl apply --kustomize apps/via/deploy
```

The network rules let via be reached from the namespace `tunnel` only, where
what brings people in from the internet runs, and let it reach the internet
over https only: neither the rest of the cluster, nor the private network
around the machine. A brig·id server on a private address needs a rule of its
own.

## What it keeps

One row per person: the brig·id server and the identifier that server gives
them here, which no other service receives. For each identity shown: its
identifier here, its name, icon and colour, as they were at the last sign-in.
For each browser signed in: the hash of its session, which ends after 30 days
or at sign-out.

In the browser, two cookies and no script: the session, and for the ten
minutes of a sign-in, what ties the server's answer to that browser.

## Working on it

```sh
cd apps/via
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The tests play the whole sign-in against a brig·id server made up for them,
which checks what a real one checks and can be told to misbehave.

`e2e/` plays it with a real one: [seedling], a browser, and a passkey that
needs no hardware. Someone creates an account on the server, signs in to via
and sees there the identities the server showed: those they ticked, or one
without its name on a server that shows one at a time. It needs Node.js, the
`seedling` program of a [release][seedling-releases], and via built:

```sh
cargo build
cd e2e
npm ci
npx playwright install chromium
SEEDLING=/path/to/seedling npx playwright test
```

The server listens on port 8080 and via on port 8090, on this machine only,
and what they write goes to a temporary directory.

[seedling]: https://github.com/brig-id/server-seedling
[seedling-releases]: https://github.com/brig-id/server-seedling/releases

To run it against a brig·id server on your machine, once registered there:

```sh
printf '%s' '<the secret>' > client-secret
VIA_PUBLIC_URL=http://localhost:8080 \
VIA_ISSUER=http://localhost:3000 \
VIA_DATA_DIR=. \
VIA_CLIENT_ID='<the identifier>' \
VIA_CLIENT_SECRET_FILE=client-secret \
cargo run
```

The image holds the program and nothing else, and runs as an unprivileged
user:

```sh
docker build -t via apps/via
```

### Languages

The pages exist in English and French, and follow the language of the browser.
Every text is a field of `Texts` in `src/i18n.rs`: a new text is a new field,
and the compiler asks for it in each language.
