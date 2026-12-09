# Developing with the demo

`--demo` opens Ondes on a made-up house instead of your speakers. Use it to
work on the interface without Sonos hardware, and for every screenshot that
leaves your Mac.

```sh
cargo run --release -- --demo
cargo run --release -- --demo --lang fr
```

## What the demo is

- **No user data.** HOME points to a fresh folder in the temporary directory
  (`$TMPDIR/ondes-demo-<pid>`), with an empty iCloud Drive in it. Your
  settings, history, service accounts and logos are never read or written.
- **No speakers.** Ondes does not search the network. Commands get the answer
  a player would give: next and previous track, playing a queue entry or a
  favourite, joining and leaving a group. The music services stay idle.
- **A fictional house, real music.** Seven rooms with Sonos models, TEST-NET
  addresses (192.0.2.x) and invented ids. The records are real: Arthur
  Verocai, Alice Coltrane, Hailu Mergia & The Walias Band, Vashti Bunyan,
  Midori Takada, Brigitte Fontaine and Cluster, with their track lists from
  MusicBrainz. NTS Radio 1 plays in the Office.
- **Covers from the network.** Album covers load from the Internet Archive
  files behind the Cover Art Archive, and the station logo from TuneIn. Without
  a connection, the demo shows placeholders.
- **The same every run.** The 42 days of history come from a fixed seed, so
  two captures of the same view match.

Everything lives in [`src/demo.rs`](src/demo.rs).

## Screenshots

Add `--screenshot` to save a PNG of the window once the rooms are in, then
quit. The real pointer is ignored, so no hover state or tooltip gets in.

```sh
target/release/ondes --demo --lang en --light --room "Living Room" \
  --size 1200x750 --wait 5 --screenshot lecture-light.png
```

| Option | Effect |
|---|---|
| `--lang en` / `--lang fr` | Interface language, whatever the system says |
| `--light` / `--dark` | Appearance |
| `--room NAME` | Open on this room's group |
| `--view historique` / `explorer` / `services` / `reglages` | Open on a view |
| `--stats DAYS` | Open the history's stats over this many days |
| `--tab 0` / `1` / `2` | Open the side panel on Queue, Favorites or Group |
| `--launcher` | Open the ⌘K launcher |
| `--mini` | Open the mini player and capture it instead of the window |
| `--tint` | Turn on the cover tint (Settings, Appearance) for this run |
| `--size WxH` | Window size in points (the PNG is at the screen's scale) |
| `--wait SECONDS` | Wait before the capture, for covers to load |

The site and the README use these captures, converted to WebP:

| Image | Command (add `--demo --lang en --light` or `--dark`) |
|---|---|
| `lecture` | `--room "Living Room" --size 1200x750` |
| `journal` | `--room "Living Room" --view historique --size 1200x750` |
| `stats` | `--room "Living Room" --view historique --stats 30 --size 1200x750` |
| `lanceur` | `--room "Living Room" --launcher --size 1200x750`, cropped to the launcher |
| `mini` | `--room Bedroom --mini` |
| `groupe`, `veille` | `--room "Living Room" --tab 2 --size 1280x1300`, cropped to the panel's cards |
| `reglages` | `--room "Living Room" --view reglages --size 1280x800` |

Take both themes, check every label for a cut-off "…", and compare the two
captures for anything that moved.
