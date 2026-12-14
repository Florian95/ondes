<p align="center">
  <img src="packaging/icon.svg" alt="Ondes icon" width="88" height="88">
</p>

<h1 align="center">Ondes</h1>

<p align="center"><strong>Your Sonos speakers, controlled from the Mac or Linux.</strong><br>A native remote for Sonos on macOS and Linux, written in Rust.</p>

<p align="center">
  <a href="#download">Download</a> ·
  <a href="CHANGELOG.md">Release notes</a> ·
  <a href="#what-it-does">What it does</a> ·
  <a href="DEMO.md">Demo mode</a> ·
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

Ondes plays music, groups rooms and sets each volume without the phone. It
talks to the speakers on the local network and needs no Sonos account. It
also keeps a history of what played in each room. It is built with [egui](https://www.egui.rs) and [fastframe](https://github.com/crmne/fastframe).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/img/lecture-dark.webp">
  <img src="site/img/lecture-light.webp" alt="The Ondes window: the rooms of the house on the left, what the Living Room and Kitchen group plays in the middle, its queue on the right.">
</picture>

## What it does

Ondes next to the Sonos app for Mac. In bold, what Ondes does better.

| | Ondes | Sonos app for Mac |
|---|---|---|
| **Rooms** | | |
| Add or remove a room from a group | **One switch per room** | In a grouping window |
| Rename a room | **Yes** | No, mobile app only |
| Scenes (rooms and volumes saved under a name) | **Yes** | No |
| **Playback** | | |
| Sleep timer | **Yes, with an optional fade that stops when you adjust the volume in Ondes** | Yes |
| Stream format (codec, Hi-Res, Dolby Atmos) | **When it is certain, radios and TV included** | No |
| Alarms | No | Yes |
| **Music** | | |
| Search | **All services at once, or one** | One service at a time |
| Launcher | **Yes, ⌘K** | No |
| Share the Mac's music library | No | Yes |
| **History** | | |
| Listening journal, room by room, with search | **Yes, with the songs radios announce** | No |
| Stats (top artists, radios, rooms) | **7 days, 30 days, a year or all time** | No |
| History shared between Macs | **Through iCloud Drive, if you turn it on** | No |
| **On the Mac** | | |
| Media keys | **Yes, and Now Playing in Control Center** | Yes |
| Menu bar item | **Yes, with the album art** | No |
| Mac volume keys on the speakers | **Yes, if you turn it on** | No |
| **System** | | |
| Runs on Linux | **Yes, X11 or Wayland** | No, macOS and Windows only |

Sonos facts checked on December 9, 2026, in
[Sonos's support page](https://support.sonos.com/en/article/supported-features-in-the-sonos-desktop-app)
and in the Sonos app for Mac 17.2.5.

<table>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="site/img/journal-dark.webp">
        <img src="site/img/journal-light.webp" alt="The History view: today's listens with their time, the station and the room.">
      </picture>
    </td>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="site/img/stats-dark.webp">
        <img src="site/img/stats-light.webp" alt="Stats over 30 days: top artists, radios and rooms.">
      </picture>
    </td>
  </tr>
  <tr>
    <td>
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="site/img/lanceur-dark.webp">
        <img src="site/img/lanceur-light.webp" alt="The ⌘K launcher listing favourites and recent listens.">
      </picture>
    </td>
    <td>
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="site/img/mini-dark.webp">
        <img src="site/img/mini-light.webp" alt="The mini player: cover, track, transport and volume for one room.">
      </picture>
    </td>
  </tr>
</table>

You can add a music service from the Services view even if you have no
Sonos favorites yet. Playback uses the account linked to your speakers.

A scene selects the first available room in its saved order. When a sleep
fade ends, Ondes restores the volume only in rooms still in the group.

If Ondes loses contact with a speaker while updating the queue, it waits
for the current track list before you can edit it again.

Ondes does not replace the Sonos app for everything: setting up speakers,
software updates, Trueplay and alarms stay there.

## Download

[Download the latest release](https://github.com/Florian95/ondes/releases/latest),
open the disk image and drag Ondes to Applications. Ondes runs on macOS 12 or
later, on Apple silicon and Intel Macs, on the same network as the speakers.
It is signed and notarized by Apple. macOS asks once for access to the local
network.

On Linux, download the `linux-x86_64` archive of the same release, extract it
and run `./ondes`. It runs on 64-bit Intel and AMD PCs with glibc 2.35 or
later (Ubuntu 22.04, Debian 12 and later). See [On Linux](#on-linux) for what
differs from the Mac.

After a connection drops, Ondes tries the speakers at their last known
addresses before searching the local network again.

## Build it

You need Rust 1.98 or later.

```sh
git clone https://github.com/Florian95/ondes
cd ondes
sh packaging/bundle.sh
open target/release/Ondes.app
```

`bundle.sh` builds the release binary, wraps it in `target/release/Ondes.app`
and signs it ad hoc for this Mac. macOS asks once for access to the local
network. To sign with a Developer ID certificate, set `ONDES_IDENTITY` to its
name. To notarize as well, set `ONDES_NOTARY_PROFILE` to a `notarytool`
keychain profile: the script builds for Apple silicon and Intel with rustup's
stable toolchain and writes `target/release/Ondes-<version>.dmg`.

To look at the interface without Sonos speakers, run the demo house:

```sh
cargo run --release -- --demo
```

[DEMO.md](DEMO.md) explains the demo and how the screenshots above are made.

### On Linux

```sh
cargo build --release
./target/release/ondes
```

It needs an X11 or Wayland session with OpenGL. The Linux build has no menu
bar item, no Mac volume keys and no history sharing, and closing the window
or Ctrl W quits Ondes. Shortcuts use Ctrl where the Mac uses ⌘, and Alt for
⌥. The media keys and the desktop's player controls go through MPRIS.
Sign-in pages open with `xdg-open`.

`sh packaging/linux.sh` builds the release archive in a Debian 12 container,
so the binary runs on older distributions too:
`target/linux/Ondes-<version>-linux-x86_64.tar.gz`.

## Privacy

Ondes talks to the speakers on your local network, to the music services to
search and browse, and to the App Store for the services' logos. There is
no Ondes server and no telemetry. The history stays in
`~/Library/Application Support/Ondes` (`~/.local/share/ondes` on Linux), or in
your iCloud Drive if you share it between Macs. The access you give a music
service stays on your computer. Removing its authorization clears that
service's cached folders and search results.

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening an issue or a pull
request. [AGENTS.md](AGENTS.md) describes the architecture.

## Acknowledgements

Ondes uses [egui](https://www.egui.rs) and the
[fastframe](https://github.com/crmne/fastframe) toolkit by Carmine Paolino,
the Inter typeface (OFL) and [Lucide](https://lucide.dev) icons (ISC).

Ondes is not affiliated with or endorsed by Sonos, Inc. Sonos is a trademark
of Sonos, Inc.

Licensed under the [MIT License](LICENSE).
