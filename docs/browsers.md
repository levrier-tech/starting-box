# Browsers

What the browsers tool is meant to be. This is a design: nothing below exists
yet, and work on it has not started.

## What it is for

A person's browsers follow them from one computer to another: bookmarks,
history, passwords, open tabs, add-ons and settings. Each identity keeps its
own, so a work browser and a personal browser never mix.

From their account on via, the person sees every browser of each identity and
the tabs open in it, and can send a link to one of them, from a phone too.

## Signing in

The browser signs in with brig·id, like every tool of Lévrier, and nothing
else: there is no password and no passkey of Lévrier's own. Once signed in,
the browser has everything it needs to read its data.

## Two levels

### One browser profile per identity

Each identity has its own browser profile and its own sync account in Lévrier.
Everything is kept apart: history, passwords, cookies, add-ons. A profile that
is compromised gives access to one identity only.

This is the way Lévrier recommends.

### One profile for the whole account

A browser that holds several identities in one profile, with Zen's workspaces
or Firefox's containers, syncs with one account: the person's Lévrier account,
covering the identities shown to Lévrier together.

Lévrier fills the containers in with the account's identities: one container
per identity, with its name, icon and colour. A container carries nothing more.
It is not linked to the sync account of that identity, and no data goes from
one to the other.

A container keeps cookies apart, so a site sees a different session in each
one. History, bookmarks, passwords and add-ons are shared by the whole profile.
The account page says so when a person chooses this way.

## Browsers it works with

Lévrier speaks the protocols of Mozilla accounts and Firefox Sync, so Firefox
and the browsers built on it, such as Zen, sync with Lévrier as they are,
without an add-on. The browser is pointed at Lévrier by one setting, which a
new computer can receive already set (below).

- **First:** Firefox and Zen on computers, Firefox for Android.
- **Later:** browsers of the Chromium family. Brave's sync service is open
  source and speaks Chromium's protocol.
- Browsers whose sync is closed (Edge, Safari, Vivaldi) cannot be supported.

## The server

One small service, on SQLite. It holds what Firefox needs from Mozilla
accounts to sign in (the sign-in pages, devices, the commands sent between
them), the token service, and Sync's storage. Signing in itself is brig·id's.

Compatibility is checked with Mozilla's own tests of Sync's storage and with
real browsers.

## What Lévrier can read

Nothing of what is synced. The browser encrypts its data before sending it, as
Firefox Sync always does, and Lévrier stores what it cannot read.

The keys come from brig·id: one per identity, and one for the account's group
of identities. They are created in the person's browser and handed to Lévrier's
sign-in page encrypted for it, at sign-in. Lévrier's server never holds them in
clear. This needs the keys of brig·id's vault (brig-id/spec#54); the vault's
storage is not needed, since Lévrier keeps the data.

Lévrier knows which browsers exist, when they sync, and how much they store.

Losing the keys loses nothing that matters: the data still lives in the
browsers, and they send it again after a reset.

## Seeing browsers on via

On via, for each identity: its browsers, the device each runs on, and the tabs
open in each, with the time they were last used. The page decrypts them itself.

From there, the person can send a tab to a browser, or close tabs on one. What
is shown is a few minutes old at most, not live.

## Links from a phone

A phone without Firefox can still send a link to the person's browsers.

1. via, added to the phone's home screen, appears in its share menu (Android).
   Towel will offer the same on every system.
2. The page asks which identity, then which browser: the one used last, or one
   the person picks.
3. The page encrypts the link for that browser. Lévrier keeps it, wakes the
   browser up, and the link opens there; if the computer is off, it opens when
   the browser next starts.

Lévrier cannot read the link. A link shared through KDE Connect instead goes
through Lévrier readable (see [Devices](devices.md)).

## A new computer

A new computer can receive its browser profiles ready: one per identity,
pointed at Lévrier, with the add-ons installed. The person signs in once per
profile, and the rest arrives through sync. Launchers that read the browser's
list of profiles show them straight away.

Preparing the profiles is done by the devices tool on that computer.

## Signed in to sites and add-ons

What follows the person: passwords, the add-ons, and the settings add-ons keep
in sync. What does not: being signed in to sites, and what an add-on keeps
only locally, such as a VPN add-on's session. The person signs in to those once
on the new computer; a password manager makes that quick.

## Open questions

- How Firefox for iOS can be pointed at Lévrier.
- How Zen syncs its workspaces, and whether a tab carries its workspace or
  container in what is synced.
- Whether Lévrier can wake browsers up through Mozilla's push service, or needs
  its own.
- How profiles prepared in advance fit Firefox's new profile manager.
- Carrying the sessions of chosen sites and add-ons to a new computer: possible
  for the Firefox family only, and a valuable target, since a session skips the
  site's own sign-in. Not before the rest works, and only site by site, chosen
  by the person.
