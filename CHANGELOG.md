# Ondes release notes

## 1.1.2

### Favorites

- In the Favorites tab, a click on an album or a playlist opens its page
  in Explore, if Ondes can search its service. Playing a favorite now takes
  a double click, radios and Sonos playlists included.

### Speakers and playback

- After a connection drops, Ondes tries the last known speaker addresses
  before searching the network again. It keeps those addresses only while
  the app is open. If Sonos cannot return the room list, Ondes keeps
  checking playback in the rooms it already knows.
- When you move the room that leads a group, Ondes waits for Sonos to
  confirm which rooms belong together.
- A scene uses the first available room in its saved order for playback.
- If Ondes loses contact during a queue edit, it waits for a fresh track
  list before letting you play, move or remove a track by position.
- Adjusting the volume in Ondes stops a sleep timer's fade, even for a
  room that just joined the group. When the timer ends, only rooms still
  in the group can get their original volume back. If a speaker changes
  volume but its reply gets lost, Ondes checks the volume it reports next.
- In the demo, adding a room just after a transfer no longer stops playback
  in the destination room.

### Music services

- You can set up a service without having any Sonos favorites or playlists.
- A late sign-in reply can no longer undo a cancellation or replace a
  newer sign-in.
- Signing out clears that service's folders and search results. Replies
  from the previous account no longer bring them back.

### Listening history

- If you rename a room after removing a listen played there, the listen
  stays out of the history, on this Mac and on the others. Ondes saves a
  removal under the room name it recorded with the listen.
- With two copies of Ondes open on the same Mac, Ondes writes a listen
  once, and an edit in one copy keeps what the other just wrote.
- If this Mac's history file is damaged, Ondes keeps the listens it can
  still read and writes the file again without the rest. If it cannot open
  the file at all, it sets it aside as `historique.illisible` and starts a
  new one. The removals and room renames saved next to it are read the
  same way.
- If Ondes cannot read another Mac's history file, it keeps showing what
  it last read from it.
- The iCloud Drive access warning in Settings appears and clears at the
  next sync, without waiting for a new listen.

### Upgrading from 1.1.1

Quit Ondes first. On macOS, open `Ondes-1.1.2.dmg` and replace Ondes in
Applications. On Linux, extract `Ondes-1.1.2-linux-x86_64.tar.gz` and run
`./ondes` in the extracted folder. Your settings and history stay in place.

The history files keep their 1.1.1 format. If you share history, update
every Mac. A Mac still on 1.1.1 ignores the removal of a listen recorded
before you renamed its room.

[Earlier releases](https://github.com/Florian95/ondes/releases)
