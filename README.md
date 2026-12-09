<p align="center">
  <img src="packaging/icon.svg" alt="Ondes icon" width="88" height="88">
</p>

<h1 align="center">Ondes</h1>

<p align="center"><strong>Your Sonos speakers, controlled from the Mac.</strong><br>A native macOS remote for Sonos, written in Rust.</p>

<p align="center">
  <a href="#download">Download</a> ·
  <a href="#what-it-does">What it does</a> ·
  <a href="DEMO.md">Demo mode</a> ·
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

Ondes plays music, groups rooms and sets each volume without the phone. It
talks to the speakers on the local network and needs no Sonos account. It
also keeps a history of what played in each room. It is built with [egui](https://www.egui.rs) and [fastframe](https://github.com/crmne/fastframe).

The interface is in English and French. Ondes follows the language of macOS,
and Settings lets you pick one.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/img/lecture-dark.webp">
  <img src="site/img/lecture-light.webp" alt="The Ondes window: the rooms of the house on the left, what the Living Room and Kitchen group plays in the middle, its queue on the right.">
</picture>

## What it does

| Feature | What you can do |
|---|---|
| **Rooms** | Add a room to a group or take it out with one switch, set the group's volume and each room's, move the music to another room, rename a room. Move and Roam show their battery. |
| **Playback** | Play, pause, skip, shuffle and repeat. Reorder the queue by dragging and save it as a Sonos playlist. See the stream's format (FLAC 24 bits · 96 kHz, Hi-Res, Dolby Atmos from the TV) when it is certain. |
| **Group settings** | Crossfade, a sleep timer that can lower the volume over its last two minutes, bass, treble, loudness, sub, night sound and dialog enhancement when the room has them. Save rooms and volumes as a scene. |
| **Search** | Search every music service linked to the speakers at once, or browse one. Press ⌘K to play a favourite, a radio or a scene by typing a few letters: "fip kitchen" plays FIP in the Kitchen. |
| **On the Mac** | A mini player above your windows, a playing view that can take the colours of the record (Settings, Appearance), a menu bar item with the album art, the media keys and Now Playing, and, if you turn it on, the Mac's volume keys on the speakers. |
| **History** | A journal of every track, station and song a radio announced, room by room, with search. Stats over 7 days, 30 days, a year or all time. Share it between your Macs through iCloud Drive, if you want. |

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

Ondes does not replace the Sonos app for everything: setting up speakers,
software updates, Trueplay and alarms stay there.

## Download

[Download the latest release](https://github.com/Florian95/ondes/releases/latest),
open the disk image and drag Ondes to Applications. Ondes runs on macOS 12 or
later, on Apple silicon and Intel Macs, on the same network as the speakers.
It is signed and notarized by Apple. macOS asks once for access to the local
network.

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

## Privacy

Ondes talks to the speakers on your local network, to the music services to
search and browse, and to the App Store for the services' logos. There is
no Ondes server and no telemetry. The history stays in
`~/Library/Application Support/Ondes`, or in your iCloud Drive if you share it
between Macs. The access you give a music service stays on the Mac.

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
