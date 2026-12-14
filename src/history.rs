//! What played, room by room: each track, each station, each song a
//! radio announced, and each album or playlist started from Ondes. Kept
//! on the Mac, one line per entry, to play it again later.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::engine::{NowPlaying, Source};
use crate::i18n::Lang;

/// How many entries the file keeps; older ones go at the next launch.
const KEPT: usize = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    Track,
    Station,
    /// A song a radio said it played: it cannot be played again, only
    /// looked for in a service.
    Aired,
}

impl Heard {
    fn code(self) -> &'static str {
        match self {
            Heard::Track => "titre",
            Heard::Station => "radio",
            Heard::Aired => "diffusé",
        }
    }

    fn from_code(code: &str) -> Option<Self> {
        Some(match code {
            "titre" => Heard::Track,
            "radio" => Heard::Station,
            "diffusé" => Heard::Aired,
            // "liste", an album started from Ondes, is no longer kept:
            // the history counts what was heard, song by song.
            _ => return None,
        })
    }
}

/// What a radio says it airs, "Artist - Title" or close to it, as a
/// search term: the separator between the two names goes.
pub fn aired_term(aired: &str) -> String {
    [" - ", " \u{2013} ", " · "]
        .iter()
        .fold(aired.to_string(), |term, separator| {
            term.replace(separator, " ")
        })
}

/// Between the rooms of a group in an entry's `room`.
pub const ROOMS_SEPARATOR: &str = ", ";

/// The rooms an entry played in. Older entries kept the group's name
/// instead ("Salon et 2 autres"), of which only the first room is known.
pub fn rooms(room: &str) -> Vec<&str> {
    if room.contains(ROOMS_SEPARATOR) {
        return room.split(ROOMS_SEPARATOR).collect();
    }
    match room.split_once(" et ") {
        Some((first, rest)) if rest.ends_with(" autres") => vec![first],
        _ => vec![room],
    }
}

/// "Salon", "Salon et Cuisine", "Salon et 2 autres".
pub fn rooms_label(room: &str) -> String {
    let list: Vec<&str> = room.split(ROOMS_SEPARATOR).collect();
    match (list.len(), crate::i18n::lang()) {
        (1, _) => room.to_string(),
        (2, Lang::Fr) => format!("{} et {}", list[0], list[1]),
        (2, Lang::En) => format!("{} & {}", list[0], list[1]),
        (n, Lang::Fr) => format!("{} et {} autres", list[0], n - 1),
        (n, Lang::En) => format!("{} + {} more", list[0], n - 1),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// When it started, in seconds since 1970.
    pub at: i64,
    pub heard: Heard,
    pub room: String,
    pub title: String,
    /// The artist, or for a song a radio aired, the station.
    pub artist: String,
    pub album: String,
    pub art: Option<String>,
    /// Its address, empty for a song a radio aired.
    pub uri: String,
}

impl Entry {
    fn line(&self) -> String {
        let art = self.art.clone().unwrap_or_default();
        [
            self.at.to_string().as_str(),
            self.heard.code(),
            &self.room,
            &self.title,
            &self.artist,
            &self.album,
            &art,
            &self.uri,
        ]
        .map(escape)
        .join("\t")
    }

    fn parse(line: &str) -> Option<Self> {
        let fields: Vec<String> = line.split('\t').map(unescape).collect();
        let [at, heard, room, title, artist, album, art, uri] = fields.as_slice() else {
            return None;
        };
        Some(Self {
            at: at.parse().ok()?,
            heard: Heard::from_code(heard)?,
            room: room.clone(),
            title: title.clone(),
            artist: artist.clone(),
            album: album.clone(),
            art: Some(art.clone()).filter(|a| !a.is_empty()),
            uri: uri.clone(),
        })
    }

    /// What a player shows between two songs, not a song: Spotify's DJ
    /// announcing the next one, a player's own state while it connects.
    fn noise(&self) -> bool {
        (self.title == "Up next" && self.album == "DJ") || self.title.starts_with("ZPSTR_")
    }

    fn with_current_rooms(&self, renames: &[Rename]) -> Self {
        Self {
            room: renamed_room(&self.room, self.at, renames),
            ..self.clone()
        }
    }

    /// The same thing heard in the same room, so a restart or a pause
    /// does not write it twice.
    fn repeats(&self, other: &Self) -> bool {
        self.heard == other.heard
            && self.room == other.room
            && self.title == other.title
            && self.artist == other.artist
    }

    /// The same listening noted by two Macs: the same thing heard in at
    /// least one same room. Their group may have been read a moment
    /// apart, so the room lists can differ.
    fn same_listening(&self, other: &Self) -> bool {
        self.heard == other.heard
            && self.title == other.title
            && self.artist == other.artist
            && rooms(&self.room)
                .iter()
                .any(|r| rooms(&other.room).contains(r))
    }
}

/// Tabs and line breaks inside a field, written so the file stays one
/// entry per line.
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// How long the history may keep an entry, in days; none keeps it all.
pub fn keep_choices() -> [(Option<u32>, &'static str); 5] {
    use crate::i18n::l;
    [
        (Some(7), l("1 semaine", "1 week")),
        (Some(30), l("1 mois", "1 month")),
        (Some(90), l("3 mois", "3 months")),
        (Some(365), l("1 an", "1 year")),
        (None, l("Toujours", "Forever")),
    ]
}

/// Two Macs open at once both note what plays: within this many
/// seconds, the same thing heard in the same rooms counts once.
const SAME_LISTENING: i64 = 120;

/// In the shared folder, when the history was last emptied, from any Mac.
const EMPTIED: &str = "historique-vide-le.txt";

/// Next to this Mac's history, when it was last emptied on this Mac
/// only: the other Macs' older entries stay hidden here.
const HIDDEN: &str = "historique-masque-le.txt";

/// The rooms renamed, one per line: when, the name until then, the new
/// one. Next to the history, and in the shared folder too.
const RENAMED: &str = "pieces-renommees.tsv";

/// How long after a rename an entry may still carry the old name: an
/// Ondes on another Mac reads the new one on its next look at the rooms.
const RENAME_LAG: i64 = 300;

/// A room renamed on the players.
#[derive(Clone, Debug, PartialEq)]
struct Rename {
    at: i64,
    from: String,
    to: String,
}

impl Rename {
    fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split('\t').map(unescape);
        Some(Self {
            at: fields.next()?.parse().ok()?,
            from: fields.next()?,
            to: fields.next()?,
        })
    }

    fn line(&self) -> String {
        format!("{}\t{}\t{}", self.at, escape(&self.from), escape(&self.to))
    }
}

/// The room an entry was heard in, by today's names: each rename made
/// after it, in turn.
fn renamed_room(room: &str, at: i64, renames: &[Rename]) -> String {
    let mut room = room.to_string();
    for rename in renames.iter().filter(|r| at < r.at + RENAME_LAG) {
        room = swap_room(&room, &rename.from, &rename.to);
    }
    room
}

/// One room's name changed in an entry's rooms: "Salon, Cuisine",
/// "Salon et 2 autres" or "Salon".
fn swap_room(room: &str, from: &str, to: &str) -> String {
    if room.contains(ROOMS_SEPARATOR) {
        return room
            .split(ROOMS_SEPARATOR)
            .map(|r| if r == from { to } else { r })
            .collect::<Vec<_>>()
            .join(ROOMS_SEPARATOR);
    }
    match room.split_once(" et ") {
        Some((first, rest)) if rest.ends_with(" autres") && first == from => {
            format!("{to} et {rest}")
        }
        _ if room == from => to.to_string(),
        _ => room.to_string(),
    }
}

/// The listenings taken out of the history, one per line: when, what
/// kind, the rooms, the title, the artist. Next to the history, and in
/// the shared folder too, for the other Macs to drop them as well.
const FORGOTTEN: &str = "ecoutes-retirees.tsv";

/// A listening taken out of the history.
#[derive(Clone, Debug, PartialEq)]
struct Forgotten {
    at: i64,
    heard: Heard,
    room: String,
    title: String,
    artist: String,
}

impl Forgotten {
    fn of(entry: &Entry) -> Self {
        Self {
            at: entry.at,
            heard: entry.heard,
            room: entry.room.clone(),
            title: entry.title.clone(),
            artist: entry.artist.clone(),
        }
    }

    fn parse(line: &str) -> Option<Self> {
        let fields: Vec<String> = line.split('\t').map(unescape).collect();
        let [at, heard, room, title, artist] = fields.as_slice() else {
            return None;
        };
        Some(Self {
            at: at.parse().ok()?,
            heard: Heard::from_code(heard)?,
            room: room.clone(),
            title: title.clone(),
            artist: artist.clone(),
        })
    }

    fn line(&self) -> String {
        [
            self.at.to_string().as_str(),
            self.heard.code(),
            &self.room,
            &self.title,
            &self.artist,
        ]
        .map(escape)
        .join("\t")
    }

    /// Whether an entry, its rooms by today's names, is this listening,
    /// as this Mac or another one noted it.
    fn covers(&self, entry: &Entry, renames: &[Rename]) -> bool {
        if (entry.at - self.at).abs() > SAME_LISTENING {
            return false;
        }
        Entry {
            at: self.at,
            heard: self.heard,
            room: renamed_room(&self.room, self.at, renames),
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: String::new(),
            art: None,
            uri: String::new(),
        }
        .same_listening(entry)
    }
}

/// A file's text, and whether it is damaged: bytes that are not text, here
/// replaced, or a last line cut short. A missing file reads as empty.
fn read_text(path: &Path) -> std::io::Result<(String, bool)> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            let damaged = matches!(text, std::borrow::Cow::Owned(_))
                || !(text.is_empty() || text.ends_with('\n'));
            Ok((text.into_owned(), damaged))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok((String::new(), false)),
        Err(error) => {
            log::warn!("historique : {error}");
            Err(error)
        }
    }
}

fn read_lines<T>(path: &Path, parse: impl Fn(&str) -> Option<T>) -> std::io::Result<Vec<T>> {
    Ok(read_text(path)?.0.lines().filter_map(parse).collect())
}

/// One of this Mac's files, and whether it is damaged. A file that cannot
/// be opened is set aside, so a new one starts.
fn read_own<T>(path: &Path, parse: impl Fn(&str) -> Option<T>) -> (Vec<T>, bool) {
    let (text, damaged) = read_text(path).unwrap_or_else(|_| {
        let _ = std::fs::rename(path, path.with_extension("illisible"));
        (String::new(), false)
    });
    (text.lines().filter_map(parse).collect(), damaged)
}

/// Adds to `mine` what `theirs` has and it lacks. Returns whether it took
/// any, and whether `theirs` lacks some of `mine`.
fn take_missing<T: PartialEq + Clone>(mine: &mut Vec<T>, theirs: &[T]) -> (bool, bool) {
    let before = mine.len();
    for item in theirs {
        if !mine.contains(item) {
            mine.push(item.clone());
        }
    }
    let took = mine.len() > before;
    (took, mine.len() > theirs.len())
}

/// The `Ondes` folder of iCloud Drive, when iCloud Drive is on.
pub fn icloud_folder() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let home = std::env::var_os("HOME")?;
    let drive = PathBuf::from(home).join("Library/Mobile Documents/com~apple~CloudDocs");
    drive.is_dir().then(|| drive.join("Ondes"))
}

/// This Mac's name, as in Réglages Système > Général > Informations.
pub fn mac_name() -> String {
    std::process::Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|name| name.trim().replace(['/', ':'], "-"))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Mac".to_string())
}

/// A Mac's file in the shared folder.
fn mac_file(mac: &str) -> String {
    format!("historique-{mac}.tsv")
}

/// The Mac a shared file belongs to.
fn file_mac(name: &str) -> Option<&str> {
    name.strip_prefix("historique-")?.strip_suffix(".tsv")
}

fn heard_line(line: &str) -> Option<Entry> {
    Entry::parse(line).filter(|e| !e.noise())
}

/// The entries of a file, oldest first.
fn read(path: &Path) -> std::io::Result<Vec<Entry>> {
    read_lines(path, heard_line)
}

fn local_changes(path: &Path) -> (Vec<Rename>, Vec<Forgotten>) {
    (
        read_own(&path.with_file_name(RENAMED), Rename::parse).0,
        read_own(&path.with_file_name(FORGOTTEN), Forgotten::parse).0,
    )
}

/// The directory stays in place even when clearing the history removes its file.
/// Dropping the handle releases the lock for other instances on this computer.
fn lock_local(path: Option<&Path>) -> std::io::Result<Option<std::fs::File>> {
    path.and_then(Path::parent)
        .map(|dir| {
            std::fs::create_dir_all(dir)?;
            let folder = std::fs::File::open(dir)?;
            folder.lock()?;
            Ok(folder)
        })
        .transpose()
        .inspect_err(|error| log::warn!("historique : {error}"))
}

/// When a file last changed and its size, to tell another process
/// wrote it.
fn stamp(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Writes the file again, swapped in whole so a full disk leaves the old
/// one. Returns whether it could.
fn write(path: &Path, oldest_first: impl Iterator<Item = String>) -> bool {
    let text: String = oldest_first.map(|line| line + "\n").collect();
    let fresh = path.with_extension("tsv.tmp");
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&fresh, text))
        .and_then(|()| std::fs::rename(&fresh, path));
    if let Err(error) = &written {
        log::warn!("historique : {error}");
    }
    written.is_ok()
}

/// Adds a line at the end of the file. Returns whether it could.
fn append(path: &Path, line: &str) -> bool {
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
        })
        .and_then(|mut file| writeln!(file, "{line}"));
    if let Err(error) = &written {
        log::warn!("historique : {error}");
    }
    written.is_ok()
}

/// Lists, newest first, what each Mac noted, a listening two Macs both
/// noted once. Each list comes oldest first, with the Mac it is from.
fn merged<'a>(lists: impl IntoIterator<Item = (usize, &'a Entry)>) -> Vec<Entry> {
    let mut all: Vec<(usize, &Entry)> = lists.into_iter().collect();
    all.sort_by_key(|(_, e)| e.at);
    let mut kept: Vec<(usize, &Entry)> = Vec::with_capacity(all.len());
    for (from, entry) in all {
        let twin = kept
            .iter()
            .rev()
            .take_while(|(_, k)| entry.at - k.at <= SAME_LISTENING)
            .any(|(other, k)| *other != from && k.same_listening(entry));
        if !twin {
            kept.push((from, entry));
        }
    }
    kept.into_iter().rev().map(|(_, e)| e.clone()).collect()
}

/// The history file and the entries read from it, newest first.
pub struct Store {
    path: Option<PathBuf>,
    /// This Mac's entries, newest first.
    own: Vec<Entry>,
    /// This Mac's and the other Macs' entries, newest first.
    pub entries: Vec<Entry>,
    /// How many days this Mac keeps its own entries, to save room;
    /// none keeps them all. The other Macs' entries all show.
    keep: Option<u32>,
    /// Up to when the history was emptied on this Mac only.
    hidden: i64,
    /// The file as this store last read or wrote it: another Ondes
    /// open at the same time writes it too.
    seen: Option<(std::time::SystemTime, u64)>,
    /// The rooms renamed, oldest first.
    renames: Vec<Rename>,
    /// The listenings taken out, from this Mac or another.
    forgotten: Vec<Forgotten>,
    shared: Option<Shared>,
}

/// The folder each Mac keeps a copy of its history in, to read the
/// others'.
struct Shared {
    dir: PathBuf,
    /// This Mac's copy.
    mine: PathBuf,
    /// Each other Mac's file, when it last changed, and its entries
    /// oldest first.
    others: Vec<(PathBuf, Option<std::time::SystemTime>, Vec<Entry>)>,
    /// Up to when the history was emptied, from any Mac.
    emptied: i64,
    /// Whether the folder could be read and written: macOS asks first.
    reachable: bool,
}

/// Who the history is shared with, for the settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Sharing {
    /// The other Macs' names.
    pub macs: Vec<String>,
    /// Whether the folder could be read and written.
    pub reachable: bool,
}

impl Store {
    fn new(path: Option<PathBuf>, own: Vec<Entry>) -> Self {
        let hidden = path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path.with_file_name(HIDDEN)).ok())
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(i64::MIN);
        let (renames, forgotten) = path.as_deref().map(local_changes).unwrap_or_default();
        let mut store = Self {
            renames,
            forgotten,
            seen: path.as_deref().and_then(stamp),
            path,
            entries: Vec::new(),
            own,
            keep: None,
            hidden,
            shared: None,
        };
        // The rooms by today's names from the start.
        store.merge();
        store
    }

    /// The file in the app's folder, `~/Library/Application Support/Ondes`.
    pub fn open() -> Self {
        Self::open_path(crate::library::data_file("historique.tsv"))
    }

    fn open_path(path: Option<PathBuf>) -> Self {
        let mut store = Self::new(path, Vec::new());
        // Not read yet: the first reload reads the file.
        store.seen = None;
        if let Ok((_lock, _)) = store.lock_and_reload()
            && store.own.len() > KEPT
        {
            store.own.truncate(KEPT);
            store.save();
            store.merge();
        }
        log::info!(
            "historique : {} écoutes lues dans {:?}",
            store.own.len(),
            store.path
        );
        store
    }

    /// Keeps entries this many days from now on, and forgets the older
    /// ones at once.
    pub fn keep(&mut self, days: Option<u32>) {
        self.keep = days;
        let Ok((_lock, _)) = self.lock_and_reload() else {
            return;
        };
        self.forget_old(crate::engine::unix_now());
    }

    /// Shares the history with the other Macs through a folder, or stops
    /// to. Each Mac writes its own file there and reads the others'.
    pub fn share(&mut self, folder: Option<PathBuf>, mac: &str) {
        log::info!("historique : partage {folder:?} pour {mac}");
        self.shared = folder.map(|dir| Shared {
            mine: dir.join(mac_file(mac)),
            dir,
            others: Vec::new(),
            emptied: i64::MIN,
            reachable: true,
        });
        if self.shared.is_some() {
            // What another Mac emptied goes before this one's copy is
            // written again.
            let Ok((_lock, _)) = self.lock_and_reload() else {
                return;
            };
            self.sync_macs();
            self.save();
        }
        self.merge();
    }

    /// Who the history is shared with, when it is.
    pub fn sharing(&self) -> Option<Sharing> {
        let shared = self.shared.as_ref()?;
        Some(Sharing {
            macs: shared
                .others
                .iter()
                .filter_map(|(path, ..)| file_mac(path.file_name()?.to_str()?).map(str::to_string))
                .collect(),
            reachable: shared.reachable,
        })
    }

    /// Reads again what another Ondes on this Mac and the other Macs
    /// changed. Returns whether the entries or the sharing did.
    pub fn sync(&mut self) -> bool {
        let sharing = self.sharing();
        let Ok((_lock, reloaded)) = self.lock_and_reload() else {
            return false;
        };
        self.sync_macs() || reloaded || sharing != self.sharing()
    }

    fn sync_macs(&mut self) -> bool {
        let renamed = self.sync_renames();
        let forgotten = self.sync_forgotten();
        if renamed || forgotten {
            self.drop_forgotten();
            self.merge();
        }
        self.sync_shared() || renamed || forgotten
    }

    /// Takes the renames another Mac made, and gives it this one's.
    fn sync_renames(&mut self) -> bool {
        let Some(shared) = &self.shared else {
            return false;
        };
        let Ok(theirs) = read_lines(&shared.dir.join(RENAMED), Rename::parse) else {
            return false;
        };
        let (took, they_lack) = take_missing(&mut self.renames, &theirs);
        if took {
            self.renames.sort_by_key(|r| r.at);
        }
        if took || they_lack {
            self.save_renames();
        }
        took
    }

    /// Takes the listenings another Mac took out, and gives it this one's.
    fn sync_forgotten(&mut self) -> bool {
        let Some(shared) = &self.shared else {
            return false;
        };
        let Ok(theirs) = read_lines(&shared.dir.join(FORGOTTEN), Forgotten::parse) else {
            return false;
        };
        let (took, they_lack) = take_missing(&mut self.forgotten, &theirs);
        if took || they_lack {
            self.save_forgotten();
        }
        took
    }

    /// Keep the lock through the write so a second instance cannot append
    /// between reading the history and replacing it.
    fn lock_and_reload(&mut self) -> std::io::Result<(Option<std::fs::File>, bool)> {
        let lock = lock_local(self.path.as_deref())?;
        let Some(path) = &self.path else {
            return Ok((lock, false));
        };
        let now = stamp(path);
        let (renames, forgotten) = local_changes(path);
        let mut changed = self.renames != renames || self.forgotten != forgotten;
        (self.renames, self.forgotten) = (renames, forgotten);
        if now != self.seen {
            let (mut own, damaged) = read_own(path, heard_line);
            own.reverse();
            changed |= self.own != own;
            self.own = own;
            self.seen = now;
            if damaged {
                // Written again, the next listen starts on a line of its own.
                self.save();
            }
        }
        if changed {
            self.merge();
        }
        Ok((lock, changed))
    }

    fn sync_shared(&mut self) -> bool {
        let Some(shared) = &mut self.shared else {
            return false;
        };
        let emptied = std::fs::read_to_string(shared.dir.join(EMPTIED))
            .ok()
            .and_then(|text| text.trim().parse::<i64>().ok())
            .unwrap_or(i64::MIN);
        let purge = emptied > shared.emptied;
        shared.emptied = shared.emptied.max(emptied);
        let mut found = Vec::new();
        let listed = std::fs::read_dir(&shared.dir);
        shared.reachable = listed.is_ok();
        for item in listed.into_iter().flatten().flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            // A file iCloud has not downloaded yet: ask for it.
            if let Some(real) = name
                .strip_prefix('.')
                .and_then(|n| n.strip_suffix(".icloud"))
            {
                if file_mac(real).is_some() {
                    let path = shared.dir.join(real);
                    std::thread::spawn(move || {
                        let _ = std::process::Command::new("brctl")
                            .arg("download")
                            .arg(path)
                            .status();
                    });
                }
                continue;
            }
            let path = item.path();
            if file_mac(&name).is_none() || path == shared.mine {
                continue;
            }
            found.push((path, item.metadata().and_then(|m| m.modified()).ok()));
        }
        let before = shared.others.len();
        shared
            .others
            .retain(|(path, ..)| found.iter().any(|(f, _)| f == path));
        let mut changed = purge || shared.others.len() != before;
        for (path, modified) in found {
            let known = shared.others.iter_mut().find(|(p, ..)| *p == path);
            if known.as_ref().is_some_and(|known| known.1 == modified) {
                continue;
            }
            // A file that cannot be read keeps what was last read from it.
            let Ok(entries) = read(&path) else {
                continue;
            };
            match known {
                Some(known) => (known.1, known.2) = (modified, entries),
                None => shared.others.push((path, modified, entries)),
            }
            changed = true;
        }
        if purge {
            log::info!("historique : vidé ailleurs jusqu'à {emptied}");
            let before = self.own.len();
            self.own.retain(|e| e.at > emptied);
            if self.own.len() != before {
                self.save();
            }
        }
        if changed {
            self.merge();
            log::info!(
                "historique : {} autres Mac, {} écoutes ici, {} en tout",
                self.shared.as_ref().map_or(0, |s| s.others.len()),
                self.own.len(),
                self.entries.len()
            );
        }
        changed
    }

    /// Writes this Mac's entries again, here and in the shared folder.
    fn save(&mut self) {
        let lines: Vec<String> = self.own.iter().rev().map(Entry::line).collect();
        if let Some(path) = &self.path {
            write(path, lines.iter().cloned());
            self.seen = stamp(path);
        }
        if let Some(shared) = &mut self.shared {
            shared.reachable = write(&shared.mine, lines.into_iter());
        }
    }

    /// Lists this Mac's and the other Macs' entries together.
    /// The rooms by today's names, whenever an entry was noted.
    fn merge(&mut self) {
        let renames = &self.renames;
        let kept = |e: &Entry| !self.forgotten.iter().any(|f| f.covers(e, renames));
        let mut lists: Vec<(usize, Entry)> = self
            .own
            .iter()
            .rev()
            .map(|e| (0, e.with_current_rooms(renames)))
            .filter(|(_, e)| kept(e))
            .collect();
        if let Some(shared) = &self.shared {
            for (mac, (.., entries)) in shared.others.iter().enumerate() {
                lists.extend(
                    entries
                        .iter()
                        .filter(|e| e.at > shared.emptied && e.at > self.hidden)
                        .map(|e| (mac + 1, e.with_current_rooms(renames)))
                        .filter(|(_, e)| kept(e)),
                );
            }
        }
        self.entries = merged(lists.iter().map(|(mac, e)| (*mac, e)));
    }

    /// Notes that a room was renamed on the players: what was heard there
    /// before shows under the new name.
    pub fn renamed(&mut self, at: i64, from: &str, to: &str) {
        let Ok((_lock, _)) = self.lock_and_reload() else {
            return;
        };
        self.renames.push(Rename {
            at,
            from: from.to_string(),
            to: to.to_string(),
        });
        self.save_renames();
        self.drop_forgotten();
        self.merge();
    }

    /// Takes a listening out of the history, as shown: on this Mac, and
    /// on the others when shared.
    pub fn forget(&mut self, entry: &Entry) {
        // Save the name at playback. The displayed name may have belonged
        // to a different room before the latest rename.
        let original = self
            .own
            .iter()
            .chain(
                self.shared
                    .iter()
                    .flat_map(|shared| &shared.others)
                    .flat_map(|(_, _, entries)| entries),
            )
            .find(|e| e.at == entry.at && e.with_current_rooms(&self.renames) == *entry);
        let forgotten = Forgotten::of(original.unwrap_or(entry));
        let Ok((_lock, _)) = self.lock_and_reload() else {
            return;
        };
        log::info!("historique : retiré {} de {}", entry.title, entry.at);
        self.forgotten.push(forgotten);
        self.save_forgotten();
        self.drop_forgotten();
        self.merge();
    }

    /// Takes what was forgotten out of this Mac's file.
    fn drop_forgotten(&mut self) {
        if self.forgotten.is_empty() {
            return;
        }
        let renames = &self.renames;
        let forgotten = &self.forgotten;
        let before = self.own.len();
        self.own.retain(|e| {
            let today = e.with_current_rooms(renames);
            !forgotten.iter().any(|f| f.covers(&today, renames))
        });
        if self.own.len() != before {
            self.save();
        }
    }

    /// Writes the listenings taken out again, here and in the shared
    /// folder.
    fn save_forgotten(&mut self) {
        let lines = || self.forgotten.iter().map(Forgotten::line);
        if let Some(path) = &self.path {
            write(&path.with_file_name(FORGOTTEN), lines());
        }
        if let Some(shared) = &self.shared {
            write(&shared.dir.join(FORGOTTEN), lines());
        }
    }

    /// Writes the renames again, here and in the shared folder.
    fn save_renames(&mut self) {
        let lines = || self.renames.iter().map(Rename::line);
        if let Some(path) = &self.path {
            write(&path.with_file_name(RENAMED), lines());
        }
        if let Some(shared) = &self.shared {
            write(&shared.dir.join(RENAMED), lines());
        }
    }

    /// Drops what is older than the kept days, files included. Returns
    /// whether anything went.
    fn forget_old(&mut self, now: i64) -> bool {
        let Some(days) = self.keep else {
            return false;
        };
        let since = now - i64::from(days) * 86_400;
        let before = self.own.len();
        self.own.retain(|e| e.at >= since);
        if self.own.len() == before {
            return false;
        }
        log::info!(
            "historique : {} jours gardés, {before} écoutes à {}",
            days,
            self.own.len()
        );
        self.save();
        self.merge();
        true
    }

    /// Adds an entry unless it repeats the last one of its room and
    /// kind. Returns whether the history changed here or in another instance.
    pub fn note(&mut self, entry: Entry) -> bool {
        let Ok((_lock, reloaded)) = self.lock_and_reload() else {
            return false;
        };
        let today = entry.with_current_rooms(&self.renames);
        let last = self
            .entries
            .iter()
            .find(|e| e.room == today.room && e.heard == today.heard);
        let forgotten = self
            .forgotten
            .iter()
            .any(|f| f.covers(&today, &self.renames));
        if entry.noise() || forgotten || last.is_some_and(|last| last.repeats(&today)) {
            return reloaded;
        }
        let line = entry.line();
        if let Some(path) = &self.path {
            append(path, &line);
            self.seen = stamp(path);
        }
        if let Some(shared) = &mut self.shared {
            shared.reachable = append(&shared.mine, &line);
        }
        let now = entry.at;
        self.own.insert(0, entry);
        self.forget_old(now);
        self.merge();
        true
    }

    /// Empties the history. Shared, either on every Mac, or on this one
    /// only: what it noted goes, and what the others noted until now is
    /// hidden here but stays on them.
    pub fn clear(&mut self, everywhere: bool) {
        let Ok(_lock) = lock_local(self.path.as_deref()) else {
            return;
        };
        log::info!("historique : vidé ici, partout : {everywhere}");
        self.own.clear();
        if let Some(path) = &self.path {
            let _ = std::fs::remove_file(path);
            self.seen = None;
        }
        let now = crate::engine::unix_now();
        let Some(shared) = &mut self.shared else {
            self.merge();
            return;
        };
        let _ = std::fs::remove_file(&shared.mine);
        if everywhere {
            let marked = std::fs::write(shared.dir.join(EMPTIED), now.to_string());
            if let Err(error) = &marked {
                log::warn!("historique : {error}");
            }
            shared.reachable = marked.is_ok();
            shared.emptied = now;
        } else {
            self.hidden = now;
            if let Some(path) = &self.path
                && let Err(error) = std::fs::write(path.with_file_name(HIDDEN), now.to_string())
            {
                log::warn!("historique : {error}");
            }
        }
        self.merge();
    }
}

/// What a group's new reading adds to the history: the track that
/// started, the station tuned to, the song a radio now announces.
pub fn heard(
    room: &str,
    before: &NowPlaying,
    after: &NowPlaying,
    track_uri: &str,
    media_uri: &str,
    at: i64,
) -> Vec<Entry> {
    let entry = |heard, title: &str, artist: &str, uri: &str| Entry {
        at,
        heard,
        room: room.to_string(),
        title: title.to_string(),
        artist: artist.to_string(),
        album: if heard == Heard::Track {
            after.album.clone()
        } else {
            String::new()
        },
        art: if heard == Heard::Aired {
            None
        } else {
            after.art.clone()
        },
        uri: uri.to_string(),
    };
    let mut entries = Vec::new();
    match after.source {
        Source::Queue | Source::Connect(_) if !after.title.is_empty() => {
            if (&after.title, &after.subtitle) != (&before.title, &before.subtitle) {
                entries.push(entry(
                    Heard::Track,
                    &after.title,
                    &after.subtitle,
                    track_uri,
                ));
            }
        }
        Source::Radio if !after.title.is_empty() => {
            let tuned = before.source != Source::Radio || before.title != after.title;
            if tuned {
                entries.push(entry(Heard::Station, &after.title, "", media_uri));
            }
            if !after.subtitle.is_empty() && (tuned || before.subtitle != after.subtitle) {
                entries.push(entry(Heard::Aired, &after.subtitle, &after.title, ""));
            }
        }
        _ => {}
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_history_forgets_what_is_older_than_kept() {
        let day = 86_400;
        let at = |days_ago: i64| Entry {
            at: 100 * day - days_ago * day,
            heard: Heard::Track,
            room: "Salon".into(),
            title: format!("{days_ago}"),
            artist: String::new(),
            album: String::new(),
            art: None,
            uri: String::new(),
        };
        let mut store = Store::new(None, vec![at(1), at(10), at(40)]);
        assert!(!store.forget_old(100 * day));
        store.keep = Some(30);
        assert!(store.forget_old(100 * day));
        let left: Vec<&str> = store.entries.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(left, ["1", "10"]);
    }

    fn now(source: Source, title: &str, subtitle: &str) -> NowPlaying {
        NowPlaying {
            title: title.into(),
            subtitle: subtitle.into(),
            source,
            ..NowPlaying::default()
        }
    }

    #[test]
    fn lines_survive_tabs_and_line_breaks() {
        let entry = Entry {
            at: 1_765_180_800,
            heard: Heard::Track,
            room: "Salon".into(),
            title: "Un\ttitre\nsur deux lignes \\ fin".into(),
            artist: "Batida".into(),
            album: String::new(),
            art: None,
            uri: "x-sonos-http:track%3a1.flac?sid=31&sn=13".into(),
        };
        assert_eq!(Entry::parse(&entry.line()), Some(entry));
        assert_eq!(Entry::parse("pas une entrée"), None);
    }

    #[test]
    fn a_new_track_is_heard_once() {
        let before = now(Source::Queue, "Ruckus", "Stand High Patrol");
        let after = now(Source::Queue, "Particles", "Ólafur Arnalds");
        let entries = heard("Salon", &before, &after, "x-sonos-http:t", "", 1);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].heard, Heard::Track);
        assert_eq!(entries[0].uri, "x-sonos-http:t");
        assert!(heard("Salon", &after, &after, "x-sonos-http:t", "", 2).is_empty());
    }

    #[test]
    fn an_aired_song_is_looked_up_without_its_dash() {
        assert_eq!(
            aired_term("Mulatu Astatke - Yègellé Tezeta"),
            "Mulatu Astatke Yègellé Tezeta"
        );
        assert_eq!(
            aired_term("Yègellé Tezeta · Mulatu Astatke"),
            "Yègellé Tezeta Mulatu Astatke"
        );
        // A dash inside a name stays.
        assert_eq!(
            aired_term("Jean-Michel Jarre - Oxygène"),
            "Jean-Michel Jarre Oxygène"
        );
    }

    #[test]
    fn a_radio_gives_its_station_then_its_songs() {
        let off = NowPlaying::default();
        let fip = now(Source::Radio, "FIP", "Nina Simone - Feeling Good");
        let entries = heard("Salon", &off, &fip, "", "x-sonosapi-stream:fip", 1);
        let kinds: Vec<Heard> = entries.iter().map(|e| e.heard).collect();
        assert_eq!(kinds, [Heard::Station, Heard::Aired]);
        assert_eq!(entries[1].artist, "FIP");
        assert!(entries[1].uri.is_empty());
        let next = now(Source::Radio, "FIP", "Fela Kuti - Zombie");
        let entries = heard("Salon", &fip, &next, "", "x-sonosapi-stream:fip", 2);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].title, "Fela Kuti - Zombie");
    }

    #[test]
    fn the_same_track_after_a_restart_is_not_noted_again() {
        let mut store = Store::new(None, Vec::new());
        let entry = Entry {
            at: 1,
            heard: Heard::Track,
            room: "Salon".into(),
            title: "Ruckus".into(),
            artist: "Stand High Patrol".into(),
            album: String::new(),
            art: None,
            uri: "u".into(),
        };
        assert!(store.note(entry.clone()));
        assert!(!store.note(Entry {
            at: 2,
            ..entry.clone()
        }));
        assert!(store.note(Entry {
            room: "Bureau".into(),
            ..entry
        }));
        assert_eq!(store.entries.len(), 2);
    }

    #[test]
    fn rooms_are_read_from_new_and_older_entries() {
        assert_eq!(
            rooms("Salon, Cuisine, Bureau"),
            ["Salon", "Cuisine", "Bureau"]
        );
        assert_eq!(rooms("Salon"), ["Salon"]);
        assert_eq!(rooms("Bureau Flo 3 et 2 autres"), ["Bureau Flo 3"]);
        assert_eq!(rooms_label("Salon, Cuisine, Bureau"), "Salon et 2 autres");
        assert_eq!(rooms_label("Salon, Cuisine"), "Salon et Cuisine");
        assert_eq!(rooms_label("Salon"), "Salon");
    }

    fn track(at: i64, room: &str, title: &str) -> Entry {
        Entry {
            at,
            heard: Heard::Track,
            room: room.into(),
            title: title.into(),
            artist: "Stand High Patrol".into(),
            album: String::new(),
            art: None,
            uri: "u".into(),
        }
    }

    #[test]
    fn what_another_ondes_writes_shows_here() {
        let dir = std::env::temp_dir().join(format!("ondes-deux-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("historique.tsv");
        let mut a = Store::new(Some(path.clone()), Vec::new());
        let mut b = Store::new(Some(path.clone()), Vec::new());
        assert!(a.note(track(1_000, "Salon", "Ruckus")));
        assert!(!a.sync());
        assert!(b.note(track(1_100, "Bureau", "Midnight Walk")));
        assert!(a.sync());
        let titles: Vec<&str> = a.entries.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["Midnight Walk", "Ruckus"]);
        b.clear(false);
        assert!(a.sync());
        assert!(a.entries.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn forgetting_a_track_keeps_what_another_instance_wrote() {
        let dir = std::env::temp_dir().join(format!("ondes-deux-retire-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("historique.tsv");
        let mut a = Store::new(Some(path.clone()), vec![]);
        let mut b = Store::new(Some(path.clone()), vec![]);
        let first = track(1_000, "Salon", "Ruckus");
        let second = track(1_100, "Bureau", "Midnight Walk");
        let third = track(1_200, "Salon", "Lonely Day");
        a.note(first.clone());
        b.note(second.clone());
        b.sync();
        a.note(third.clone());
        b.forget(&second);
        assert_eq!(read(&path).unwrap(), [first.clone(), third.clone()]);
        a.forget(&first);
        assert_eq!(read(&path).unwrap(), [third]);
        assert_eq!(
            read_lines(&dir.join(FORGOTTEN), Forgotten::parse)
                .unwrap()
                .len(),
            2
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_instances_recording_the_same_track_write_it_once() {
        let dir = std::env::temp_dir().join(format!("ondes-deux-titre-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("historique.tsv");
        let a = Store::new(Some(path.clone()), vec![]);
        let b = Store::new(Some(path.clone()), vec![]);
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for mut store in [a, b] {
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    store.note(track(1_000, "Salon", "Ruckus"));
                });
            }
        });
        assert_eq!(read(&path).unwrap(), [track(1_000, "Salon", "Ruckus")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn damaged_renames_keep_the_lines_that_can_be_read() {
        let dir = std::env::temp_dir().join(format!("ondes-renommages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = Store::new(Some(dir.join("historique.tsv")), vec![]);
        store.note(track(1_000, "Salon", "Ruckus"));
        store.renamed(2_000, "Salon", "Bureau");
        let path = dir.join(RENAMED);
        std::fs::write(&path, b"2000\tSalon\tBureau\n\xff\n").unwrap();
        store.renamed(3_000, "Bureau", "Cuisine");
        assert_eq!(store.entries[0].room, "Cuisine");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "2000\tSalon\tBureau\n3000\tBureau\tCuisine\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_renamed_room_keeps_its_history_under_the_new_name() {
        let dir = std::env::temp_dir().join(format!("ondes-renomme-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("historique.tsv");
        let mut store = Store::new(Some(path.clone()), Vec::new());
        store.note(track(1_000, "Bureau", "Ruckus"));
        store.note(track(1_100, "Bureau, Salon", "Midnight Walk"));
        store.note(track(1_200, "Bureau et 2 autres", "Ruckus"));
        store.renamed(2_000, "Bureau", "Atelier");
        // A Mac still on the old name a moment after.
        store.note(track(2_060, "Bureau", "Lonely Day"));
        // The old name, given to another room much later.
        store.renamed(9_000, "Salon", "Bureau");
        store.note(track(10_000, "Bureau", "Attack"));
        let rooms = |store: &Store| -> Vec<String> {
            store.entries.iter().rev().map(|e| e.room.clone()).collect()
        };
        let today = [
            "Atelier",
            "Atelier, Bureau",
            "Atelier et 2 autres",
            "Atelier",
            "Bureau",
        ];
        assert_eq!(rooms(&store), today);
        // The file keeps what was noted; the renames are read again.
        let again = Store::new(Some(path), read_back(&dir));
        assert_eq!(rooms(&again), today);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn read_back(dir: &Path) -> Vec<Entry> {
        let mut entries = read(&dir.join("historique.tsv")).unwrap();
        entries.reverse();
        entries
    }

    #[test]
    fn a_rename_reaches_the_other_macs() {
        let dir =
            std::env::temp_dir().join(format!("ondes-renomme-partage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut a = Store::new(None, Vec::new());
        a.share(Some(dir.clone()), "Mac A");
        let mut b = Store::new(None, Vec::new());
        b.share(Some(dir.clone()), "Mac B");
        assert!(b.note(track(1_000, "Bureau", "Ruckus")));
        a.renamed(2_000, "Bureau", "Atelier");
        assert!(b.sync());
        assert_eq!(b.entries[0].room, "Atelier");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_shared_deletion_survives_a_rename_before_the_next_sync() {
        let dir = std::env::temp_dir().join(format!("ondes-retire-renomme-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut a = Store::new(None, vec![]);
        let mut b = Store::new(None, vec![]);
        a.share(Some(dir.clone()), "Mac A");
        b.share(Some(dir.clone()), "Mac B");
        b.note(track(1_000, "Salon", "Ruckus"));
        a.sync();
        a.forget(&a.entries[0].clone());
        a.renamed(2_000, "Salon", "Bureau");
        assert!(a.entries.is_empty());
        b.sync();
        assert!(b.entries.is_empty());
        assert!(read(&dir.join(mac_file("Mac B"))).unwrap().is_empty());
        assert!(b.note(track(2_100, "Bureau", "Ruckus")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_a_listen_in_a_reused_room_keeps_the_other_room() {
        let dir = std::env::temp_dir().join(format!("ondes-reused-name-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut a = Store::new(None, vec![]);
        let mut b = Store::new(None, vec![]);
        a.share(Some(dir.clone()), "Mac A");
        b.share(Some(dir.clone()), "Mac B");
        b.note(track(1_000, "Cuisine", "Ruckus"));
        b.note(track(1_030, "Salon", "Ruckus"));
        a.sync();
        a.renamed(2_000, "Salon", "Bureau");
        a.renamed(3_000, "Cuisine", "Salon");
        a.forget(&track(1_000, "Salon", "Ruckus"));
        assert_eq!(a.entries, [track(1_030, "Bureau", "Ruckus")]);
        b.sync();
        assert_eq!(b.entries, [track(1_030, "Bureau", "Ruckus")]);
        assert_eq!(
            read(&dir.join(mac_file("Mac B"))).unwrap(),
            [track(1_030, "Salon", "Ruckus")]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_late_rename_also_removes_the_local_copy() {
        let dir = std::env::temp_dir().join(format!("ondes-retire-tard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = Store::new(Some(dir.join("historique.tsv")), vec![]);
        store.note(track(1_000, "Salon", "Ruckus"));
        store.forget(&track(1_000, "Bureau", "Ruckus"));
        store.renamed(1_050, "Salon", "Bureau");
        assert!(read_back(&dir).is_empty());
        assert!(!store.note(track(1_060, "Salon", "Ruckus")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_listening_taken_out_leaves_the_history_and_its_file() {
        let dir = std::env::temp_dir().join(format!("ondes-retire-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("historique.tsv");
        let mut store = Store::new(Some(path.clone()), Vec::new());
        assert!(store.note(track(1_000, "Salon", "Ruckus")));
        assert!(store.note(track(1_200, "Salon", "Midnight Walk")));
        let shown = store.entries[1].clone();
        store.forget(&shown);
        let titles =
            |entries: &[Entry]| entries.iter().map(|e| e.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&store.entries), ["Midnight Walk"]);
        assert_eq!(titles(&read_back(&dir)), ["Midnight Walk"]);
        // Heard again later, it counts again.
        assert!(store.note(track(1_900, "Salon", "Ruckus")));
        // And after a restart, what was taken out stays out.
        let mut own = read(&path).unwrap();
        own.reverse();
        let reopened = Store::new(Some(path), own);
        assert_eq!(titles(&reopened.entries), ["Ruckus", "Midnight Walk"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_listening_taken_out_on_one_mac_goes_on_the_others() {
        let dir = std::env::temp_dir().join(format!("ondes-retire-partage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut a = Store::new(None, Vec::new());
        a.share(Some(dir.clone()), "Mac A");
        let mut b = Store::new(None, Vec::new());
        b.share(Some(dir.clone()), "Mac B");
        // Both Macs noted it; B shows it once and takes it out.
        assert!(a.note(track(1_000, "Bureau", "Ruckus")));
        assert!(b.note(track(1_020, "Bureau", "Ruckus")));
        assert!(b.sync());
        assert_eq!(b.entries.len(), 1);
        let shown = b.entries[0].clone();
        b.forget(&shown);
        assert!(b.entries.is_empty());
        assert!(a.sync());
        assert!(a.entries.is_empty());
        // Gone from A's own copy too, not only hidden.
        assert_eq!(
            std::fs::read_to_string(dir.join(mac_file("Mac A"))).unwrap(),
            ""
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_plays_between_songs_is_not_noted() {
        let mut store = Store::new(None, Vec::new());
        let mut dj = track(1_000, "Salon", "Up next");
        dj.album = "DJ".into();
        assert!(!store.note(dj));
        assert!(!store.note(track(1_010, "Salon", "ZPSTR_BUFFERING")));
        assert!(store.note(track(1_020, "Salon", "Up next")));
    }

    #[test]
    fn two_macs_noting_the_same_listening_count_once() {
        let mine = [track(1_000, "Salon", "Ruckus")];
        let theirs = [
            track(1_030, "Salon, Cuisine", "Ruckus"),
            track(1_100, "Bureau", "Midnight Walk"),
            track(1_500, "Salon", "Ruckus"),
        ];
        let lists = mine
            .iter()
            .map(|e| (0, e))
            .chain(theirs.iter().map(|e| (1, e)));
        let titles: Vec<(i64, String)> =
            merged(lists).into_iter().map(|e| (e.at, e.title)).collect();
        assert_eq!(
            titles,
            [
                (1_500, "Ruckus".to_string()),
                (1_100, "Midnight Walk".to_string()),
                (1_000, "Ruckus".to_string()),
            ]
        );
    }

    #[test]
    fn macs_share_their_history_and_its_emptying() {
        let dir = std::env::temp_dir().join(format!("ondes-partage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut a = Store::new(None, Vec::new());
        a.share(Some(dir.clone()), "Mac A");
        let mut b = Store::new(None, Vec::new());
        b.share(Some(dir.clone()), "Mac B");
        assert!(a.note(track(1_000, "Salon", "Ruckus")));
        assert!(b.note(track(1_030, "Salon", "Ruckus")));
        assert!(b.note(track(1_100, "Bureau", "Midnight Walk")));
        assert!(a.sync());
        assert_eq!(a.entries.len(), 2);
        assert_eq!(
            a.sharing(),
            Some(Sharing {
                macs: vec!["Mac B".to_string()],
                reachable: true
            })
        );
        // Already there from the other Mac: not written twice.
        assert!(!a.note(track(1_120, "Bureau", "Midnight Walk")));
        // On B only: B's own entries go, A keeps its own.
        b.clear(false);
        assert!(b.entries.is_empty());
        assert!(a.sync());
        assert_eq!(a.entries.len(), 1);
        assert!(b.note(track(1_300, "Bureau", "Midnight Walk")));
        b.sync();
        assert_eq!(b.entries.len(), 1);
        // On every Mac.
        b.clear(true);
        assert!(a.sync());
        assert!(a.entries.is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.join(mac_file("Mac A"))).unwrap(),
            ""
        );
        a.share(None, "Mac A");
        assert_eq!(a.sharing(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_cannot_be_read_keeps_what_was_last_read() {
        let dir = std::env::temp_dir().join(format!("ondes-illisible-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let shared = dir.join("partage");
        let mut a = Store::new(Some(dir.join("historique.tsv")), Vec::new());
        a.share(Some(shared.clone()), "Mac A");
        let mut b = Store::new(None, Vec::new());
        b.share(Some(shared.clone()), "Mac B");
        assert!(a.note(track(1_000, "Salon", "Ruckus")));
        assert!(b.note(track(2_000, "Bureau", "Midnight Walk")));
        assert!(a.sync());
        let titles = |store: &Store| -> Vec<String> {
            store.entries.iter().map(|e| e.title.clone()).collect()
        };
        // A folder in its place: reading it fails.
        let theirs = shared.join(mac_file("Mac B"));
        std::fs::remove_file(&theirs).unwrap();
        std::fs::create_dir(&theirs).unwrap();
        assert!(!a.sync());
        assert_eq!(titles(&a), ["Midnight Walk", "Ruckus"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_history_keeps_the_listens_that_can_be_read() {
        let dir = std::env::temp_dir().join(format!("ondes-abime-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("historique.tsv");
        let heard = track(1_000, "Salon", "Ruckus");
        // Bytes that are not text, then a line cut short.
        let mut damaged = (heard.line() + "\n").into_bytes();
        damaged.extend(b"\xff\xfe\n2000\ttrack\tBur");
        std::fs::write(&path, damaged).unwrap();
        let mut store = Store::open_path(Some(path.clone()));
        assert_eq!(store.entries, std::slice::from_ref(&heard));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), heard.line() + "\n");
        let next = track(2_000, "Bureau", "Midnight Walk");
        assert!(store.note(next.clone()));
        assert_eq!(Store::open_path(Some(path)).entries, [next, heard]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rewrite_that_fails_leaves_the_history_as_it_was() {
        let dir = std::env::temp_dir().join(format!("ondes-plein-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("historique.tsv");
        // A folder where the new file is prepared: writing it fails.
        std::fs::create_dir_all(dir.join("historique.tsv.tmp")).unwrap();
        let heard = track(1_000, "Salon", "Ruckus");
        let damaged = heard.line() + "\n2000\ttrack\tBur";
        std::fs::write(&path, &damaged).unwrap();
        assert_eq!(Store::open_path(Some(path.clone())).entries, [heard]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_history_that_cannot_be_opened_is_set_aside_for_a_new_one() {
        let dir = std::env::temp_dir().join(format!("ondes-illisible-ici-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("historique.tsv");
        // A folder in its place: reading it fails.
        std::fs::create_dir_all(&path).unwrap();
        let mut store = Store::open_path(Some(path.clone()));
        assert!(dir.join("historique.illisible").is_dir());
        let heard = track(1_000, "Salon", "Ruckus");
        assert!(store.note(heard.clone()));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), heard.line() + "\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_a_long_history_keeps_its_newest_entries() {
        let dir = std::env::temp_dir().join(format!("ondes-long-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("historique.tsv");
        let one_too_many: String = (0..=5_000)
            .map(|at| track(at, "Salon", "Ruckus").line() + "\n")
            .collect();
        std::fs::write(&path, one_too_many).unwrap();
        let store = Store::open_path(Some(path.clone()));
        assert_eq!(store.entries.len(), 5_000);
        assert_eq!(read(&path).unwrap().first().map(|e| e.at), Some(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_shared_folder_that_goes_away_shows_in_the_sharing() {
        let dir = std::env::temp_dir().join(format!("ondes-partage-perdu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = Store::new(None, Vec::new());
        store.share(Some(dir.clone()), "Mac A");
        assert!(store.sharing().is_some_and(|sharing| sharing.reachable));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(store.sync());
        assert!(store.sharing().is_some_and(|sharing| !sharing.reachable));
    }

    #[test]
    fn keeping_few_days_trims_this_mac_only() {
        let dir = std::env::temp_dir().join(format!("ondes-garder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut a = Store::new(None, Vec::new());
        a.share(Some(dir.clone()), "Mac A");
        let mut b = Store::new(None, Vec::new());
        b.share(Some(dir.clone()), "Mac B");
        assert!(a.note(track(1_000, "Salon", "Ruckus")));
        assert!(b.note(track(2_000, "Bureau", "Midnight Walk")));
        // Long ago both: A keeps a week of its own, and still sees B's.
        a.keep(Some(7));
        a.sync();
        let titles: Vec<&str> = a.entries.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["Midnight Walk"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
