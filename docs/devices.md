# Devices

What the devices tool is meant to be. This is a design: nothing below exists
yet, and work on it has not started.

## What it is for

A person's computers and phones work together through Lévrier: send a link or
a file to another device, see the phone's notifications on the computer, share
the clipboard, make a lost phone ring, run an action on a machine.

Devices are grouped by identity. A work phone and a work laptop exchange
notifications and files with each other, not with the devices of a personal
identity.

Lévrier sits in the middle, so a device that is off receives what was sent to
it when it comes back, and rules decide what goes where (for example: the
phone's notifications reach the work laptop on weekdays only).

## Two ways in

- **Towel**, Lévrier's own app, one per device. It speaks only Lévrier's
  protocol and gets every feature.
- **Compatibility** with apps people already use, starting with KDE Connect.
  Lévrier's server speaks their protocol, sometimes with fewer features.

The translation always happens on the server. A notification from a phone
running KDE Connect reaches a computer running Towel through Lévrier; Towel
never speaks another protocol itself.

## Towel

Towel is the entry point to Lévrier on a device: the devices tool first, other
tools of Lévrier later.

- **It connects out to Lévrier**, over HTTPS. Nothing has to be opened on a
  home router, it works on any network, mobile ones included, and it goes
  through the public access provider of the installation.
- **Signing in is done with brig·id**, in the system's browser. Lévrier then
  gives the device its own credential, which can be revoked from the account.
- **Messages between Towel devices are encrypted end to end.** Lévrier stores
  and forwards them without being able to read them.
- **Platforms:** Linux, Android, Windows and macOS. iOS comes later, possibly
  with fewer features, since iOS lets an app do little in the background and
  nothing with other apps' notifications.

## KDE Connect compatibility

Lévrier appears to KDE Connect apps as **one device, named Lévrier**. Each
device pairs once with it, and Lévrier forwards what it receives to the other
devices of the same identity.

### Where it works

KDE Connect is made for a local network. A device announces itself, and the
device that hears the announcement opens the connection back to it. Adding a
device "by IP address" in the app only sends the announcement to that address:
Lévrier must still open a connection to the phone or the computer.

So a KDE Connect device reaches Lévrier when both are:

- on the same local network (an installation at home, with devices at home),
  or
- on the same private network, such as a VPN.

It does not work across a home router or a mobile network, which refuse
connections opened from outside. The protocol is also not HTTP, so it does not
go through a public access provider that only carries HTTP: it needs a port
open on the machine, or the VPN.

### What it can do

First: notifications, clipboard, sharing links and files, battery level, ping,
ringing a device, commands, text messages. Features that are a live stream
(remote mouse and keyboard, browsing the phone's files, a second screen) are
not relayed.

### What Lévrier can read

KDE Connect encrypts the connection between two devices. With Lévrier in the
middle, that encryption ends at Lévrier, so Lévrier can read what a KDE
Connect device sends or receives: notifications, text messages, clipboard.
The account page says so for each device that uses KDE Connect. Between two
Towel devices, Lévrier still reads nothing.

## Actions from other services

Lévrier can show actions offered by another service on the devices: in Towel,
and in KDE Connect's list of commands.

The first one is **Canonical Landscape**, for Ubuntu machines already managed
by it:

- update a machine, reboot it;
- install Towel on it, from the Snap Store.

An action that changes a machine asks for a confirmation on the device that
starts it.

## Open questions

- Towel's protocol, and how messages are encrypted for several devices of one
  identity.
- Whether the snap of Towel can read the clipboard and show notifications with
  strict confinement, or needs classic confinement.
- Which parts of Landscape's REST API cover snaps, and its terms for personal
  use.
