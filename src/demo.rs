//! `--demo`: a made-up house playing real records, for screenshots,
//! recorded tours and trying Ondes without Sonos speakers. HOME points to
//! a fresh folder in the temporary directory, so the user's settings,
//! history and accounts are never read. The rooms are invented; the
//! albums and tracks are real, their covers come from the Cover Art
//! Archive and the station logo from TuneIn. Commands get the answer a
//! player would give.

use std::sync::Arc;
use std::time::Instant;

use crate::engine::{
    Audio, Command, Group, Model, NowPlaying, Playback, Repeat, Room, Source, Surround,
};
use crate::history::{Entry, Heard};
use crate::quality::Quality;
use crate::sonos::{Battery, Item};

/// Points HOME to an empty folder of its own, with an iCloud Drive in
/// it, so settings, history and caches never reach the user's.
///
/// # Safety
/// Call before any other thread starts: it changes the environment.
pub unsafe fn sandbox_home() {
    let home = std::env::temp_dir().join(format!("ondes-demo-{}", std::process::id()));
    let icloud = home.join("Library/Mobile Documents/com~apple~CloudDocs");
    if let Err(error) = std::fs::create_dir_all(&icloud) {
        log::warn!("démo : {error}");
    }
    // SAFETY: the caller runs this before any thread reads the environment.
    unsafe {
        std::env::set_var("HOME", &home);
        // On Linux eframe and `data_file` would go there before HOME.
        std::env::remove_var("XDG_DATA_HOME");
    }
}

/// A real record: its tracks and their lengths in seconds, as
/// MusicBrainz lists them, and its front cover in the Cover Art Archive
/// (release id, then image id).
struct Album {
    title: &'static str,
    artist: &'static str,
    cover: &'static str,
    tracks: &'static [(&'static str, u32)],
}

const ALBUMS: [Album; 7] = [
    Album {
        title: "Arthur Verocai",
        artist: "Arthur Verocai",
        cover: "c2b5b5b1-7fdf-4838-a5a5-7f563bf74f57-10963084848",
        tracks: &[
            ("Caboclo", 172),
            ("Pelas sombras", 136),
            ("Sylvia", 182),
            ("Presente Grego", 152),
            ("Dedicada a ela", 213),
            ("Seriado", 105),
            ("Na boca do sol", 174),
            ("Velho parente", 140),
            ("O mapa", 162),
            ("Karina (Domingo no Grajaú)", 316),
        ],
    },
    Album {
        title: "Journey in Satchidananda",
        artist: "Alice Coltrane",
        cover: "2efc9b51-ab8a-3b10-883d-5821a6da989e-18788031122",
        tracks: &[
            ("Journey in Satchidananda", 400),
            ("Shiva‐Loka", 398),
            ("Stopover Bombay", 174),
            ("Something about John Coltrane", 585),
            ("Isis and Osiris", 690),
        ],
    },
    Album {
        title: "Tche Belew",
        artist: "Hailu Mergia & The Walias Band",
        cover: "e7239afe-ca48-42cf-8e5e-2abcbe1aa892-8838203563",
        tracks: &[
            ("Tche Belew", 308),
            ("Yemiasleks Fikir", 257),
            ("Yikirta Lemminalehu", 225),
            ("Musicawi Silt", 240),
            ("Lomi Tera-Tera", 256),
            ("Woghenei", 247),
            ("Ibakish Tarekigne", 248),
            ("Birtukane", 340),
            ("Eti Gual Blenai", 307),
            ("Yenuro Tesfa Alegne", 109),
        ],
    },
    Album {
        title: "Just Another Diamond Day",
        artist: "Vashti Bunyan",
        cover: "e632ec9f-3ddc-4892-b16c-4d8a8d1e75cd-19967164831",
        tracks: &[
            ("Diamond Day", 107),
            ("Glow Worms", 136),
            ("Lily Pond", 84),
            ("Timothy Grub", 196),
            ("Where I Like to Stand", 142),
            ("Swallow Song", 136),
            ("Window Over the Bay", 107),
            ("Rose Hip November", 148),
            ("Come Wind Come Rain", 127),
            ("Hebridean Sun", 74),
            ("Rainbow River", 203),
            ("Trawlerman's Song", 117),
            ("Jog Along Bess", 216),
            ("Iris's Song for Us", 94),
        ],
    },
    Album {
        title: "Through the Looking Glass",
        artist: "Midori Takada",
        cover: "8a10ec27-c4a6-4efd-8ad5-a5d724cb2695-36437242861",
        tracks: &[
            ("Mr. Henri Rousseau’s Dream", 716),
            ("Crossing", 526),
            ("Trompe-l’œil", 328),
            ("Catastrophe Σ", 910),
        ],
    },
    Album {
        title: "Comme à la radio",
        artist: "Brigitte Fontaine",
        cover: "6d60033f-3af5-4551-923e-790d928d37b8-1231297138",
        tracks: &[
            ("Comme à la radio", 485),
            ("Tanka II", 116),
            ("Léo", 23),
            ("Le Brouillard", 205),
            ("J’ai vingt‐six ans", 184),
            ("L’Été, l’été", 238),
            ("Encore", 88),
            ("Les Petits Chevaux", 58),
            ("Tanka I", 106),
            ("Lettre à monsieur le chef de gare de la Tour de Carol", 361),
        ],
    },
    Album {
        title: "Zuckerzeit",
        artist: "Cluster",
        cover: "f01b0986-4d6d-40c0-af73-91b0c72e7671-4418601453",
        tracks: &[
            ("Hollywood", 286),
            ("Caramel", 189),
            ("Rote Riki", 360),
            ("Rosa", 251),
            ("Caramba", 237),
            ("Fotschi Tong", 258),
            ("James", 202),
            ("Marzipan", 194),
            ("Rotor", 160),
            ("Heiße Lippen", 141),
        ],
    },
];

/// A real station, and real songs it could air.
const STATION: &str = "NTS Radio 1";
const STATION_URI: &str = "x-sonosapi-stream:s150238?sid=254&flags=8224&sn=0";
const STATION_ART: &str = "https://cdn-profiles.tunein.com/s150238/images/logoq.jpg";
const AIRED: [(&str, &str); 8] = [
    ("Kakashi", "Yasuaki Shimizu"),
    ("Ponta de Areia", "Milton Nascimento"),
    ("Nautilus", "Bob James"),
    ("Tche Belew", "Hailu Mergia & The Walias Band"),
    ("Hollywood", "Cluster"),
    ("Caboclo", "Arthur Verocai"),
    ("Crossing", "Midori Takada"),
    ("Shiva-Loka", "Alice Coltrane"),
];

/// The Internet Archive file behind the cover, so that loading eight at
/// once does not hit the Cover Art Archive's rate limit.
fn album_art(index: usize) -> String {
    let cover = ALBUMS[index].cover;
    let release = &cover[..36];
    format!("https://archive.org/download/mbid-{release}/mbid-{cover}_thumb500.jpg")
}

/// A random walk the same on every run, so screenshots repeat.
struct Dice(u64);

impl Dice {
    fn next(&mut self, below: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % below.max(1)
    }
}

/// A soundbar with its sub and two rear speakers.
fn home_theater() -> Room {
    let mut room = room(
        "01",
        "Living Room",
        &["Arc Ultra", "Sub 4", "Era 300", "Era 300"],
        30,
    );
    room.speakers = 1;
    room.sub = true;
    room.surrounds = true;
    room
}

fn room(id: &str, name: &str, models: &[&str], volume: u8) -> Room {
    Room {
        uuid: format!("RINCON_DEMO{id}"),
        name: name.into(),
        // TEST-NET-1: an address no network routes.
        ip: format!("192.0.2.{}", id.parse::<u8>().unwrap_or(1)),
        speakers: models.len(),
        models: models.iter().map(|m| (*m).to_string()).collect(),
        volume,
        mute: false,
        battery: None,
        sub: false,
        surrounds: false,
    }
}

/// What a group plays from an album: one of its tracks, `elapsed` in.
fn from_album(index: usize, track: usize, elapsed: u32) -> NowPlaying {
    let album = &ALBUMS[index];
    let (title, duration) = album.tracks[track];
    NowPlaying {
        title: title.into(),
        subtitle: album.artist.into(),
        album: album.title.into(),
        art: Some(album_art(index)),
        duration: Some(duration),
        elapsed: Some(elapsed),
        sampled: Instant::now(),
        source: Source::Queue,
        service: None,
        uri: format!("x-file-cifs://demo/{index}/{track}.flac"),
        address: String::new(),
        track: track as u32 + 1,
        quality: Some(Quality {
            codec: Some("FLAC"),
            bits: Some(24),
            rate: Some(96_000),
            kbps: None,
            lossless: true,
            layout: None,
        }),
    }
}

fn station_playing() -> NowPlaying {
    NowPlaying {
        title: STATION.into(),
        subtitle: format!("{} · {}", AIRED[0].0, AIRED[0].1),
        art: Some(STATION_ART.into()),
        source: Source::Radio,
        uri: STATION_URI.into(),
        address: STATION_URI.into(),
        quality: Some(Quality {
            codec: Some("AAC"),
            bits: None,
            rate: None,
            kbps: Some(192),
            lossless: false,
            layout: None,
        }),
        ..NowPlaying::default()
    }
}

fn group(rooms: Vec<Room>, playback: Playback, now: NowPlaying, volume: u8) -> Group {
    let mut group = Group::alone(rooms[0].clone());
    group.rooms = rooms;
    group.playback = playback;
    group.now = now;
    group.volume = volume;
    group
}

/// The house as it stands when the demo opens.
pub fn model() -> Model {
    let mut patio = room("05", "Patio", &["Move 2"], 22);
    patio.battery = Some(Battery {
        level: 76,
        charging: false,
    });
    let mut living = group(
        vec![home_theater(), room("02", "Kitchen", &["Era 100"], 24)],
        Playback::Playing,
        from_album(0, 2, 74),
        28,
    );
    living.crossfade = true;
    living.sleep = Some(25 * 60);
    living.repeat = Repeat::All;
    let groups = vec![
        living,
        group(
            vec![room("03", "Office", &["Era 300"], 18)],
            Playback::Playing,
            station_playing(),
            18,
        ),
        group(
            vec![room("04", "Bedroom", &["Era 100", "Era 100"], 12)],
            Playback::Paused,
            from_album(3, 5, 61),
            12,
        ),
        group(vec![patio], Playback::Stopped, NowPlaying::default(), 22),
        group(
            vec![room("06", "Bathroom", &["Era 100"], 20)],
            Playback::Stopped,
            NowPlaying::default(),
            20,
        ),
        group(
            vec![room("07", "Studio", &["Five"], 35)],
            Playback::Paused,
            from_album(6, 2, 48),
            35,
        ),
    ];
    let audio = groups
        .iter()
        .flat_map(|g| &g.rooms)
        .map(|room| {
            let home_theater = room.models.iter().any(|m| m.starts_with("Arc"));
            let audio = Audio {
                bass: if home_theater { 2 } else { 0 },
                treble: 0,
                loudness: true,
                night: home_theater.then_some(false),
                dialog: home_theater.then_some(true),
                sub: room.sub.then_some(3),
                sub_on: room.sub.then_some(true),
                surround: room.surrounds.then_some(Surround {
                    on: true,
                    tv: 2,
                    music: 0,
                    full: false,
                }),
            };
            (room.uuid.clone(), audio)
        })
        .collect();
    let queue = (groups[0].id.clone(), Arc::new(album_items(0)));
    Model {
        status: crate::engine::Status::Ready,
        groups,
        library_read: true,
        favorites: Arc::new(favorites()),
        playlists: Arc::new(playlists()),
        queue,
        audio,
        history: Arc::new(history()),
        ..Model::default()
    }
}

/// An album's tracks as a queue lists them.
fn album_items(index: usize) -> Vec<Item> {
    let album = &ALBUMS[index];
    album
        .tracks
        .iter()
        .enumerate()
        .map(|(track, (title, duration))| Item {
            id: format!("Q:0/{}", track + 1),
            title: (*title).into(),
            artist: album.artist.into(),
            album: album.title.into(),
            art: Some(album_art(index)),
            uri: format!("x-file-cifs://demo/{index}/{track}.flac"),
            duration: Some(*duration),
            ..Item::default()
        })
        .collect()
}

fn album_item(index: usize, id: String) -> Item {
    let album = &ALBUMS[index];
    Item {
        id,
        title: album.title.into(),
        artist: album.artist.into(),
        album: album.title.into(),
        art: Some(album_art(index)),
        uri: format!("x-rincon-cpcontainer:demo-album-{index}"),
        description: "Album".into(),
        ..Item::default()
    }
}

fn favorites() -> Vec<Item> {
    let mut items = vec![Item {
        id: "FV:2/1".into(),
        title: STATION.into(),
        art: Some(STATION_ART.into()),
        uri: STATION_URI.into(),
        description: "Radio".into(),
        ..Item::default()
    }];
    items.extend(
        [1, 4, 2, 5]
            .iter()
            .enumerate()
            .map(|(n, index)| album_item(*index, format!("FV:2/{}", n + 2))),
    );
    items
}

fn playlists() -> Vec<Item> {
    [
        ("Sunday Morning", 3),
        ("Deep Focus", 4),
        ("Dinner Party", 0),
    ]
    .iter()
    .enumerate()
    .map(|(n, (title, art))| Item {
        id: format!("SQ:{}", n + 1),
        title: (*title).into(),
        art: Some(album_art(*art)),
        uri: format!("file:///jffs/settings/savedqueues.rsq#{}", n + 1),
        description: "Playlist Sonos".into(),
        ..Item::default()
    })
    .collect()
}

/// Six weeks of listening: mornings in the kitchen, the office's radio
/// in the day, records in the evening. Newest first.
fn history() -> Vec<Entry> {
    let now = crate::engine::unix_now();
    let day = 86_400;
    let mut dice = Dice(7);
    let rooms = [
        "Living Room, Kitchen",
        "Office",
        "Bedroom",
        "Kitchen",
        "Studio",
        "Patio",
    ];
    let mut entries = Vec::new();
    for days_ago in (0..42).rev() {
        let midnight = now - now.rem_euclid(day) - days_ago * day;
        // The radio in the office, on most weekdays.
        if days_ago % 7 < 5 && dice.next(5) > 0 {
            let mut at = midnight + 9 * 3600 + dice.next(3600) as i64;
            entries.push(Entry {
                at,
                heard: Heard::Station,
                room: "Office".into(),
                title: STATION.into(),
                artist: String::new(),
                album: String::new(),
                art: Some(STATION_ART.into()),
                uri: STATION_URI.into(),
            });
            for _ in 0..dice.next(6) + 2 {
                at += 180 + dice.next(240) as i64;
                let (title, artist) = AIRED[dice.next(AIRED.len() as u64) as usize];
                entries.push(Entry {
                    at,
                    heard: Heard::Aired,
                    room: "Office".into(),
                    title: format!("{title} · {artist}"),
                    artist: STATION.into(),
                    album: String::new(),
                    art: None,
                    uri: String::new(),
                });
            }
        }
        // One or two records, in the evening or on weekend afternoons.
        for _ in 0..dice.next(2) + 1 {
            let index = dice.next(ALBUMS.len() as u64) as usize;
            let album = &ALBUMS[index];
            let hour = if days_ago % 7 >= 5 { 14 } else { 19 };
            let mut at = midnight + hour * 3600 + dice.next(3 * 3600) as i64;
            let room = rooms[dice.next(rooms.len() as u64) as usize];
            let first = dice.next(3) as usize;
            let count = dice.next(album.tracks.len() as u64 - first as u64) as usize + 3;
            for (track, (title, duration)) in
                album.tracks.iter().enumerate().skip(first).take(count)
            {
                entries.push(Entry {
                    at,
                    heard: Heard::Track,
                    room: room.into(),
                    title: (*title).into(),
                    artist: album.artist.into(),
                    album: album.title.into(),
                    art: Some(album_art(index)),
                    uri: format!("x-file-cifs://demo/{index}/{track}.flac"),
                });
                at += i64::from(*duration);
            }
        }
    }
    entries.retain(|entry| entry.at <= now);
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.at));
    entries
}

/// What the players would do with a command. The model already shows
/// what `engine::predict` expects; this settles the rest.
pub fn respond(model: &mut Model, command: &Command) {
    match command {
        Command::Focus(id) => {
            let queue = group_album(model, id).map(album_items).unwrap_or_default();
            model.queue = (id.clone(), Arc::new(queue));
        }
        Command::Next(id) => step(model, id, 1),
        Command::Previous(id) => step(model, id, -1),
        Command::PlayTrack(id, track) => {
            if let Some(index) = group_album(model, id) {
                let last = ALBUMS[index].tracks.len() - 1;
                set_now(
                    model,
                    id,
                    from_album(index, (*track as usize).saturating_sub(1).min(last), 0),
                );
            }
            model.pending.remove(&format!("track:{id}"));
        }
        Command::PlayItem(id, item) => {
            let index = ALBUMS
                .iter()
                .position(|a| a.title == item.album || a.title == item.title);
            let now = match index {
                Some(index) => from_album(index, 0, 0),
                None => station_playing(),
            };
            set_now(model, id, now);
            model.pending.remove(&format!("track:{id}"));
        }
        Command::Join(room, target) => {
            model.moves.remove(room);
            if let Some(moved) = take_room(model, room)
                && let Some(group) = model.groups.iter_mut().find(|g| &g.id == target)
            {
                group.rooms.push(moved);
            }
        }
        Command::Leave(room) => {
            model.moves.remove(room);
            if let Some(moved) = take_room(model, room) {
                model.groups.push(Group::alone(moved));
            }
        }
        _ => {}
    }
}

fn group_album(model: &Model, id: &str) -> Option<usize> {
    let group = model.group(id)?;
    ALBUMS.iter().position(|a| a.title == group.now.album)
}

fn set_now(model: &mut Model, id: &str, now: NowPlaying) {
    if let Some(group) = model.groups.iter_mut().find(|g| g.id == id) {
        group.now = now;
        group.playback = Playback::Playing;
    }
}

fn step(model: &mut Model, id: &str, by: i64) {
    if let Some(index) = group_album(model, id)
        && let Some(group) = model.group(id)
    {
        let count = ALBUMS[index].tracks.len() as i64;
        let track = (i64::from(group.now.track) - 1 + by).rem_euclid(count) as usize;
        set_now(model, id, from_album(index, track, 0));
    }
    model.pending.remove(&format!("track:{id}"));
}

/// Takes a room out of its group; a group left empty goes.
fn take_room(model: &mut Model, uuid: &str) -> Option<Room> {
    let group = model
        .groups
        .iter_mut()
        .find(|g| g.rooms.iter().any(|r| r.uuid == uuid))?;
    let at = group.rooms.iter().position(|r| r.uuid == uuid)?;
    let room = group.rooms.remove(at);
    if group.rooms.is_empty() {
        model.groups.retain(|g| !g.rooms.is_empty());
    } else if group.id == uuid {
        // The group follows its new first room, as Sonos names it.
        group.id = group.rooms[0].uuid.clone();
    }
    Some(room)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_house_opens_ready_with_a_queue() {
        let model = model();
        assert_eq!(model.status, crate::engine::Status::Ready);
        assert_eq!(model.queue.0, model.groups[0].id);
        assert_eq!(model.queue.1.len(), ALBUMS[0].tracks.len());
    }

    #[test]
    fn history_is_newest_first_and_in_the_past() {
        let entries = history();
        assert!(entries.len() > 200);
        assert!(entries.windows(2).all(|w| w[0].at >= w[1].at));
        assert!(entries[0].at <= crate::engine::unix_now());
    }

    #[test]
    fn a_room_leaves_then_joins() {
        let mut model = model();
        let kitchen = "RINCON_DEMO02".to_string();
        let living = model.groups[0].id.clone();
        respond(&mut model, &Command::Leave(kitchen.clone()));
        assert_eq!(model.groups[0].rooms.len(), 1);
        assert!(model.groups.iter().any(|g| g.id == kitchen));
        // As the window marks it when the switch is clicked.
        model
            .moves
            .insert(kitchen.clone(), (living.clone(), std::time::Instant::now()));
        respond(&mut model, &Command::Join(kitchen.clone(), living.clone()));
        assert!(!model.moving(&kitchen));
        assert_eq!(model.group(&living).map(|g| g.rooms.len()), Some(2));
        assert!(!model.groups.iter().any(|g| g.id == kitchen));
    }

    #[test]
    fn aired_songs_are_noted_like_the_engine_notes_them() {
        // The engine keeps a radio's song as the title and the station as
        // the artist (history.rs), so the journal says "On NTS Radio 1".
        let aired: Vec<_> = history()
            .into_iter()
            .filter(|e| e.heard == Heard::Aired)
            .collect();
        assert!(!aired.is_empty());
        assert!(
            aired
                .iter()
                .all(|e| e.artist == STATION && e.title.contains(" · "))
        );
    }

    #[test]
    fn covers_name_a_release_then_an_image() {
        for (index, album) in ALBUMS.iter().enumerate() {
            assert_eq!(album.cover.as_bytes()[36], b'-', "{}", album.title);
            let release = &album.cover[..36];
            assert!(album_art(index).contains(&format!("/mbid-{release}/mbid-{release}-")));
        }
    }

    #[test]
    fn next_wraps_round_the_album() {
        let mut model = model();
        let id = model.groups[0].id.clone();
        respond(&mut model, &Command::PlayTrack(id.clone(), 12));
        respond(&mut model, &Command::Next(id.clone()));
        assert_eq!(model.group(&id).map(|g| g.now.track), Some(1));
    }
}
