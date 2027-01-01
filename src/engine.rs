//! The worker thread: it owns every network call, polls the players and
//! keeps a [`Model`] the interface reads each frame. The interface never
//! waits on the network; it sends [`Command`]s and draws the model.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::catalog::{self, Playing};
use crate::history::{self, Store};
use crate::i18n::{Lang, l};
use crate::sonos::{Client, Item, Media, Member, Position, TopologyGroup, discover, refusal};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playback {
    Playing,
    Paused,
    Stopped,
    Loading,
}

impl Playback {
    /// Playing, or about to: a player loading a track shows Pause, as it
    /// will play.
    pub fn sounds(self) -> bool {
        matches!(self, Self::Playing | Self::Loading)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Nothing,
    Queue,
    Radio,
    Tv,
    LineIn,
    /// Another app plays to the room (Spotify Connect, AirPlay).
    Connect(&'static str),
}

impl Source {
    /// Whether the player can skip and seek: a queue, or another app's.
    pub fn steps(&self) -> bool {
        matches!(self, Self::Queue | Self::Connect(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Clone, Debug)]
pub struct Room {
    pub uuid: String,
    pub name: String,
    pub ip: String,
    pub speakers: usize,
    /// The models of the players that make it ("Era 100", "Era 100").
    pub models: Vec<String>,
    pub volume: u8,
    pub mute: bool,
    /// A portable speaker's battery, as the topology last said.
    pub battery: Option<crate::sonos::Battery>,
    /// A sub is paired to it.
    pub sub: bool,
    /// Rear speakers are paired to its soundbar.
    pub surrounds: bool,
}

impl Room {
    /// Its players' models, alike ones counted: "2 × Era 100",
    /// "Beam + Sub Mini". Empty before they are read.
    pub fn makeup(&self) -> String {
        let mut counted: Vec<(&str, usize)> = Vec::new();
        for model in &self.models {
            match counted.iter_mut().find(|(name, _)| name == model) {
                Some((_, count)) => *count += 1,
                None => counted.push((model, 1)),
            }
        }
        counted
            .iter()
            .map(|(name, count)| match count {
                1 => (*name).to_string(),
                n => format!("{n} × {name}"),
            })
            .collect::<Vec<_>>()
            .join(" + ")
    }
}

#[derive(Clone, Debug)]
pub struct NowPlaying {
    pub title: String,
    pub subtitle: String,
    pub album: String,
    pub art: Option<String>,
    pub duration: Option<u32>,
    pub elapsed: Option<u32>,
    pub sampled: Instant,
    pub source: Source,
    /// The music service, read from the track's address ("Qobuz").
    pub service: Option<&'static str>,
    /// The track's address, which names it in its service.
    pub uri: String,
    /// What plays this again from a favourite: the station for a radio,
    /// the track otherwise; empty for the TV and the inputs.
    pub address: String,
    pub track: u32,
    /// What the stream is made of, when the player says it.
    pub quality: Option<crate::quality::Quality>,
}

impl Default for NowPlaying {
    fn default() -> Self {
        Self {
            title: String::new(),
            subtitle: String::new(),
            album: String::new(),
            art: None,
            duration: None,
            elapsed: None,
            sampled: Instant::now(),
            source: Source::Nothing,
            service: None,
            uri: String::new(),
            address: String::new(),
            track: 0,
            quality: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Group {
    /// The coordinator's UUID, which also names the group here.
    pub id: String,
    pub rooms: Vec<Room>,
    pub playback: Playback,
    pub now: NowPlaying,
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub crossfade: bool,
    pub sleep: Option<u32>,
    /// What the TV sends, while the group plays it.
    pub tv_format: Option<crate::quality::Quality>,
}

impl Group {
    /// A group of one room, before its player has been read.
    pub(crate) fn alone(room: Room) -> Self {
        Self {
            id: room.uuid.clone(),
            rooms: vec![room],
            playback: Playback::Stopped,
            now: NowPlaying::default(),
            volume: 0,
            shuffle: false,
            repeat: Repeat::Off,
            crossfade: false,
            sleep: None,
            tv_format: None,
        }
    }

    pub fn coordinator(&self) -> &Room {
        &self.rooms[0]
    }

    /// Where the track is now, counting the time since the player was
    /// read, and never past the track's end.
    pub fn live_elapsed(&self) -> Option<u32> {
        let now = &self.now;
        let elapsed = now.elapsed?;
        let live = if self.playback == Playback::Playing {
            elapsed + now.sampled.elapsed().as_secs() as u32
        } else {
            elapsed
        };
        Some(now.duration.map_or(live, |d| live.min(d)))
    }

    /// What the play button sends: pause while it sounds, play otherwise.
    pub fn toggle_command(&self) -> Command {
        if self.playback.sounds() {
            Command::Pause(self.id.clone())
        } else {
            Command::Play(self.id.clone())
        }
    }

    pub fn name(&self) -> String {
        let first = &self.rooms[0].name;
        match (self.rooms.len(), crate::i18n::lang()) {
            (1, _) => first.clone(),
            (2, Lang::Fr) => format!("{first} et {}", self.rooms[1].name),
            (2, Lang::En) => format!("{first} & {}", self.rooms[1].name),
            (n, Lang::Fr) => format!("{first} et {} autres", n - 1),
            (n, Lang::En) => format!("{first} + {} more", n - 1),
        }
    }

    /// Every room's name, for the history: "Salon, Cuisine".
    pub fn room_list(&self) -> String {
        self.rooms
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>()
            .join(history::ROOMS_SEPARATOR)
    }

    pub fn muted(&self) -> bool {
        self.rooms.iter().all(|r| r.mute)
    }
}

/// A room's sound settings, read when its settings are shown.
#[derive(Clone, Debug, Default)]
pub struct Audio {
    pub bass: i32,
    pub treble: i32,
    pub loudness: bool,
    pub night: Option<bool>,
    pub dialog: Option<bool>,
    pub sub: Option<i32>,
    /// The sub's switch.
    pub sub_on: Option<bool>,
    pub surround: Option<Surround>,
}

/// A home theatre's rear speakers, as the Sonos app sets them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Surround {
    pub on: bool,
    /// Their level for the TV and for music, from -15 to +15.
    pub tv: i32,
    pub music: i32,
    /// Music plays on them in full rather than as ambience.
    pub full: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Searching,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Model {
    pub status: Status,
    pub groups: Vec<Group>,
    /// The first request for favorites and playlists has finished.
    pub library_read: bool,
    pub favorites: Arc<Vec<Item>>,
    pub playlists: Arc<Vec<Item>>,
    /// The focused group's queue: its coordinator and its tracks.
    pub queue: (String, Arc<Vec<Item>>),
    pub audio: HashMap<String, Audio>,
    /// The last failed action, shown for a few seconds.
    pub error: Option<(String, Instant)>,
    /// The focused group's cover on disk, for the Now Playing panel: its
    /// address and its file.
    pub cover: Option<(String, std::path::PathBuf)>,
    /// What played, newest first.
    pub history: Arc<Vec<history::Entry>>,
    /// Who the history is shared with, when it is.
    pub sharing: Option<history::Sharing>,
    /// Values just set, by key (`state:<group>`, `vol:<room>`): readings
    /// do not overwrite them until then, while the players catch up.
    pub holds: HashMap<String, Instant>,
    /// Actions asked and not yet confirmed by the players, by key
    /// (`track:<group>`, `queue:<group>`, `fav`).
    pub pending: HashMap<String, Pending>,
    /// Rooms just moved, by UUID: the group each was sent to, and when.
    /// A topology read that does not show them there yet is not applied.
    pub moves: HashMap<String, (String, Instant)>,
    /// Since when no player answers (the Wi-Fi off, another network):
    /// what they show is old, and nothing can be sent to them.
    pub offline: Option<Instant>,
}

/// An action the players have not confirmed yet.
#[derive(Clone, Debug)]
pub struct Pending {
    /// When the player accepted it: only a reading taken after this can
    /// confirm it.
    pub done: Option<Instant>,
    /// What will play, when the action says (a track or a station).
    pub preview: Option<Item>,
    /// The group's track when asked, to see it change.
    pub before: String,
}

impl Pending {
    /// Whether it still shows: until the player answers, however long
    /// that takes, then until a reading confirms it.
    fn shows(&self) -> bool {
        self.done.is_none_or(|done| done.elapsed() < PENDING_LIMIT)
    }
}

/// How long an accepted action waits for a reading to confirm it.
const PENDING_LIMIT: Duration = Duration::from_secs(8);

impl Default for Model {
    fn default() -> Self {
        Self {
            status: Status::Searching,
            groups: Vec::new(),
            library_read: false,
            favorites: Arc::default(),
            playlists: Arc::default(),
            queue: (String::new(), Arc::default()),
            audio: HashMap::new(),
            error: None,
            cover: None,
            history: Arc::default(),
            sharing: None,
            holds: HashMap::new(),
            pending: HashMap::new(),
            moves: HashMap::new(),
            offline: None,
        }
    }
}

impl Model {
    /// Whether the players answer.
    pub fn live(&self) -> bool {
        self.offline.is_none()
    }

    /// Whether `command` can go now: one for the players waits for them
    /// to answer again rather than failing slowly on each.
    pub fn accepts(&self, command: &Command) -> bool {
        if let Command::RemoveTrack(id, _) | Command::MoveTrack(id, ..) | Command::PlayTrack(id, _) =
            command
            && (self.queue.0 != *id || self.editing_queue(id))
        {
            return false;
        }
        self.live() || !command.needs_players()
    }

    fn set_queue(&mut self, id: String, result: Result<Vec<Item>, String>) {
        // Queue commands address positions. After a failed read the old
        // position may already belong to a different track.
        let Ok(items) = result else {
            self.queue = Default::default();
            return;
        };
        self.queue = (id, Arc::new(items));
    }

    /// Known groups can still report playback when the room list fails.
    fn can_poll_groups_after_failure(&mut self, error: String) -> bool {
        if self.groups.is_empty() {
            self.status = Status::Failed(error);
            self.set_live(false);
            return false;
        }
        log::warn!("{error}");
        true
    }

    fn set_live(&mut self, live: bool) {
        match (live, self.offline) {
            (true, Some(_)) => self.offline = None,
            (false, None) => self.offline = Some(Instant::now()),
            _ => {}
        }
    }

    pub fn group(&self, id: &str) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }

    fn room_in_group(&self, id: &str, uuid: &str) -> Option<&Room> {
        self.group(id)?.rooms.iter().find(|r| r.uuid == uuid)
    }

    fn leads_group(&self, uuid: &str) -> bool {
        self.group(uuid).is_some_and(|group| group.rooms.len() > 1)
    }

    pub fn rooms(&self) -> impl Iterator<Item = &Room> {
        self.groups.iter().flat_map(|g| g.rooms.iter())
    }

    /// Every room by name, in an order that grouping does not change.
    pub fn rooms_by_name(&self) -> Vec<&Room> {
        let mut rooms: Vec<&Room> = self.rooms().collect();
        rooms.sort_by_cached_key(|r| (r.name.to_lowercase(), r.uuid.clone()));
        rooms
    }

    fn held(&self, key: &str) -> bool {
        self.holds
            .get(key)
            .is_some_and(|until| Instant::now() < *until)
    }

    fn hold(&mut self, key: String) {
        self.holds.insert(key, Instant::now() + HOLD);
    }

    /// Whether an action under `key` waits for the players.
    pub fn busy(&self, key: &str) -> bool {
        self.pending.get(key).is_some_and(Pending::shows)
    }

    /// Whether an edit of the group's queue is still out. Without a time
    /// limit: until the queue is read again, a position may name another
    /// track.
    pub fn editing_queue(&self, group: &str) -> bool {
        self.pending.contains_key(&format!("queue:{group}"))
    }

    /// Whether a room was just moved and the players have not shown it
    /// in its new group yet.
    pub fn moving(&self, room: &str) -> bool {
        self.moves
            .get(room)
            .is_some_and(|(_, at)| at.elapsed() < PENDING_LIMIT)
    }

    /// The track change a group waits for: next, previous, or something
    /// chosen to play.
    pub fn changing(&self, group: &str) -> Option<&Pending> {
        self.pending
            .get(&format!("track:{group}"))
            .filter(|p| p.shows())
    }

    /// Whether a group waits for its players: a track asked for, or a
    /// player still loading one.
    pub fn waiting(&self, group: &Group) -> bool {
        self.changing(&group.id).is_some() || group.playback == Playback::Loading
    }

    /// Shows what each group was asked to play before its players say
    /// so. For display only: the address, the queue position and the
    /// history keep what really plays.
    pub fn preview(&mut self) {
        let shown: Vec<(String, Item)> = self
            .groups
            .iter()
            .filter_map(|g| Some((g.id.clone(), self.changing(&g.id)?.preview.clone()?)))
            .collect();
        for (id, item) in shown {
            if let Some(g) = group(self, &id) {
                g.now.title = item.title;
                g.now.subtitle = item.artist;
                g.now.album = item.album;
                if item.art.is_some() {
                    g.now.art = item.art;
                }
            }
        }
    }

    fn ask(&mut self, key: String, group: &str, preview: Option<Item>) {
        let before = self.group(group).map(now_key).unwrap_or_default();
        self.pending.insert(
            key,
            Pending {
                done: None,
                preview,
                before,
            },
        );
    }
}

/// What a group plays, to see it change.
fn now_key(group: &Group) -> String {
    format!("{}\n{}", group.now.uri, group.now.title)
}

#[derive(Clone, Debug)]
pub enum Command {
    /// The group the window shows: polled every second, its queue loaded.
    Focus(String),
    Play(String),
    Pause(String),
    Next(String),
    Previous(String),
    Seek(String, u32),
    PlayTrack(String, u32),
    PlayMode(String, bool, Repeat),
    Crossfade(String, bool),
    Sleep(String, Option<u32>),
    Volume(String, u8),
    Mute(String, bool),
    GroupVolume(String, u8),
    GroupMute(String, bool),
    LoadAudio(String),
    Bass(String, i32),
    Treble(String, i32),
    Loudness(String, bool),
    Eq(String, &'static str, i32),
    /// Plays a favourite, a track or a station in a group: a collection
    /// replaces the queue, a track goes in after the one playing.
    PlayItem(String, Item),
    /// Adds to a group's queue, at its end or after the track playing.
    Enqueue(String, Item, bool),
    Join(String, String),
    Leave(String),
    RemoveTrack(String, u32),
    /// Moves a queued track (from 1) before the one at a place (one past
    /// the end puts it last).
    MoveTrack(String, u32, u32),
    /// Saves the queue as a Sonos playlist, under a name.
    SaveQueue(String, String),
    ClearQueue(String),
    /// Empties the history; shared, on every Mac or on this one only.
    ClearHistory(bool),
    /// Takes one listening out of the history, on every Mac.
    ForgetHeard(crate::history::Entry),
    /// Adds to the Sonos favourites, through a group's player.
    AddFavorite(String, Item),
    /// Removes a Sonos favourite (`FV:2/7`), through a group's player.
    RemoveFavorite(String, String),
    /// Moves what a group plays to one room, which goes on alone: the
    /// group's id, the room's UUID, the group's other rooms.
    Transfer(String, String, Vec<String>),
    /// Renames a room on the players: its UUID, its name until now, the
    /// new one.
    RenameRoom(String, String, String),
    /// How many days the history keeps; none keeps it all.
    KeepHistory(Option<u32>),
    /// Whether the history is shared with the other Macs, through
    /// iCloud Drive.
    ShareHistory(bool),
    /// Whether the volume goes down over a sleep timer's last minutes.
    FadeOnSleep(bool),
    /// Everything at once: after the Mac wakes, say.
    Refresh,
}

impl Command {
    /// Whether it goes to the players; the history is kept here.
    fn needs_players(&self) -> bool {
        !matches!(
            self,
            Command::Focus(_)
                | Command::ClearHistory(_)
                | Command::ForgetHeard(_)
                | Command::KeepHistory(_)
                | Command::ShareHistory(_)
                | Command::FadeOnSleep(_)
                | Command::Refresh
        )
    }
}

pub struct Engine {
    pub model: Arc<Mutex<Model>>,
    commands: Sender<Message>,
    ctx: egui::Context,
}

/// What the worker receives: a command, or a pass of readings done in
/// the background.
enum Message {
    Command(Command),
    /// Already applied in the demo, still sent to real speakers.
    PredictedTransfer(Command),
    Read(Instant, Vec<(Due, Reading)>),
}

impl Message {
    fn respond_in_demo(self, model: &Mutex<Model>) {
        if let Self::Command(command) = self
            && let Ok(mut model) = model.lock()
        {
            crate::demo::respond(&mut model, &command);
        }
    }
}

impl Engine {
    pub fn start(ctx: egui::Context) -> Self {
        let model = Arc::new(Mutex::new(Model::default()));
        let (commands, receiver) = channel();
        let shared = Arc::clone(&model);
        let own = commands.clone();
        let worker_ctx = ctx.clone();
        std::thread::Builder::new()
            .name("sonos".into())
            .spawn(move || Worker::new(shared, receiver, own, worker_ctx).run())
            .expect("the worker thread starts");
        Self {
            model,
            commands,
            ctx,
        }
    }

    /// The `--demo` house: `model` as it opens, and commands answered by
    /// `demo::respond` instead of players.
    pub fn demo(ctx: egui::Context, model: Model) -> Self {
        let model = Arc::new(Mutex::new(model));
        let (commands, receiver) = channel::<Message>();
        let shared = Arc::clone(&model);
        let worker_ctx = ctx.clone();
        std::thread::Builder::new()
            .name("demo".into())
            .spawn(move || {
                while let Ok(message) = receiver.recv() {
                    message.respond_in_demo(&shared);
                    worker_ctx.request_repaint();
                }
            })
            .expect("the demo thread starts");
        Self {
            model,
            commands,
            ctx,
        }
    }

    /// Shows what the command changes at once, then hands it to the
    /// worker: a click never waits for the players to answer.
    pub fn send(&self, command: Command) {
        let Ok(mut model) = self.model.lock() else {
            return;
        };
        if !model.accepts(&command) {
            return;
        }
        let message = if predict(&mut model, &command) {
            Message::PredictedTransfer(command)
        } else {
            Message::Command(command)
        };
        drop(model);
        // A click from the tray or a media key brings no egui event.
        self.ctx.request_repaint();
        // The worker only stops with the app.
        let _ = self.commands.send(message);
    }

    pub fn snapshot(&self) -> Model {
        self.model.lock().map(|m| m.clone()).unwrap_or_default()
    }
}

/// How long a value the user just set wins over what polling reads, so a
/// slider does not jump back while the player catches up.
const HOLD: Duration = Duration::from_millis(1800);

struct Worker {
    model: Arc<Mutex<Model>>,
    receiver: Receiver<Message>,
    /// For the background reads to post their answers.
    own: Sender<Message>,
    ctx: egui::Context,
    client: Client,
    seed: Option<String>,
    focus: Option<String>,
    /// Whether a pass of readings is out.
    reading: bool,
    /// When the last command on a group or a room ended: a reading taken
    /// before is out of date.
    acted: HashMap<String, Instant>,
    last_topology: Option<Instant>,
    last_light: HashMap<String, Instant>,
    last_settings: HashMap<String, Instant>,
    last_favorites: Option<Instant>,
    queue_key: (String, u32, Option<Instant>),
    media: HashMap<String, Media>,
    /// Each group's last track address, to read the media only when it
    /// changes.
    tracks: HashMap<String, String>,
    /// The last cover tried, saved or not, so a failed download is not
    /// retried on every pass.
    cover_tried: Option<String>,
    /// Each player's model by its address, read once.
    models: HashMap<String, String>,
    history: Store,
    /// When the other Macs' history was last read.
    last_shared: Option<Instant>,
    /// Each group's song as last read while it played: a song that
    /// shows while the player is still loading it counts once it plays.
    last_heard: HashMap<String, NowPlaying>,
    fade_on_sleep: bool,
    /// Each running sleep timer: the time it had left when read, and when.
    sleep_clocks: HashMap<String, (u32, Instant)>,
    /// The groups whose volume goes down as their timer ends.
    fades: HashMap<String, Fade>,
}

/// How long before a sleep timer ends the volume starts going down.
const FADE: u32 = 120;

/// A group fading out as its sleep timer ends.
struct Fade {
    /// The group's volume when the fade began.
    from: u8,
    /// The last volume set, to see the user take over.
    last: u8,
    /// A player may apply the volume even if the reply never arrives.
    unconfirmed: Option<u8>,
    /// Each room's volume when the fade began, set again once it stops.
    rooms: Vec<(String, u8)>,
    /// The user moved the volume: the fade stops and gives nothing back.
    dropped: bool,
}

impl Fade {
    fn observe(&mut self, volume: u8) {
        if self.unconfirmed == Some(volume) {
            self.last = volume;
            self.unconfirmed = None;
        }
    }

    /// Check membership just before each write. Another room may have
    /// moved while the previous player was answering.
    fn volumes_to_restore(
        &self,
        model: &Mutex<Model>,
        id: &str,
    ) -> impl Iterator<Item = (&str, String, u8)> {
        self.rooms.iter().filter_map(move |(uuid, volume)| {
            let model = model.lock().ok()?;
            let room = model.room_in_group(id, uuid)?;
            Some((uuid.as_str(), room.ip.clone(), *volume))
        })
    }
}

/// A group volume command names its coordinator, also one of the rooms.
fn stop_fade(fades: &mut HashMap<String, Fade>, model: &Mutex<Model>, uuid: &str) {
    if let Ok(model) = model.lock() {
        for (id, fade) in fades {
            if model.room_in_group(id, uuid).is_some() {
                fade.dropped = true;
            }
        }
    }
}

/// What a sleeping group's fade does next.
#[derive(Debug, PartialEq)]
enum Step {
    Wait,
    /// The timer entered its last minutes: keep the volumes as they are.
    Start,
    /// Set the group's volume lower.
    Lower(u8),
    /// The user changed the volume by hand.
    Drop,
    /// The fade ended after the user took over: nothing to give back.
    Forget,
    /// Give each room its volume back.
    Restore,
}

/// The next step of a group's fade, from the time its timer has left
/// (none once it is off), whether it plays, and its volume now.
fn fade_step(fade: Option<&Fade>, left: Option<u32>, playing: bool, volume: u8, on: bool) -> Step {
    let running = playing && on && left.is_some_and(|left| left <= FADE);
    let Some(fade) = fade else {
        return if running { Step::Start } else { Step::Wait };
    };
    match (running, fade.dropped) {
        // Stopped by the timer, timer off or put back, fading turned off.
        (false, true) => Step::Forget,
        (false, false) => Step::Restore,
        (true, true) => Step::Wait,
        (true, false) if volume < fade.last || volume > fade.last.saturating_add(2) => Step::Drop,
        (true, false) => {
            let target = faded(fade.from, left.unwrap_or(0));
            if target < fade.last {
                Step::Lower(target)
            } else {
                Step::Wait
            }
        }
    }
}

/// The volume a fade sets with `left` seconds to go.
fn faded(from: u8, left: u32) -> u8 {
    (u32::from(from) * left.min(FADE)).div_ceil(FADE) as u8
}

impl Worker {
    fn new(
        model: Arc<Mutex<Model>>,
        receiver: Receiver<Message>,
        own: Sender<Message>,
        ctx: egui::Context,
    ) -> Self {
        Self {
            model,
            receiver,
            own,
            ctx,
            client: Client::new(),
            seed: None,
            focus: None,
            reading: false,
            acted: HashMap::new(),
            last_topology: None,
            last_light: HashMap::new(),
            last_settings: HashMap::new(),
            last_favorites: None,
            queue_key: (String::new(), 0, None),
            media: HashMap::new(),
            tracks: HashMap::new(),
            cover_tried: None,
            models: HashMap::new(),
            history: Store::open(),
            last_shared: None,
            last_heard: HashMap::new(),
            fade_on_sleep: true,
            sleep_clocks: HashMap::new(),
            fades: HashMap::new(),
        }
    }

    fn run(mut self) {
        self.publish_history();
        loop {
            match self.receiver.recv_timeout(Duration::from_millis(200)) {
                Ok(first) => {
                    let mut commands = Vec::new();
                    let mut passes = Vec::new();
                    for message in std::iter::once(first).chain(self.receiver.try_iter()) {
                        match message {
                            Message::Command(command) | Message::PredictedTransfer(command) => {
                                commands.push(command)
                            }
                            Message::Read(started, readings) => passes.push((started, readings)),
                        }
                    }
                    for command in coalesce(commands) {
                        self.apply(command);
                    }
                    for (started, readings) in passes {
                        self.reading = false;
                        let answered = readings.iter().any(|(_, r)| r.reached());
                        if answered {
                            self.with_model(|m| m.set_live(true));
                        } else if !readings.is_empty() {
                            if self.seed.is_none() {
                                self.with_model(|m| m.set_live(false));
                            } else {
                                self.last_topology = None;
                            }
                        }
                        for (due, reading) in readings {
                            self.apply_reading(&due, reading, started);
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            // Here, not in the poll: the history stays shared without
            // the players.
            if stale(self.last_shared, Duration::from_secs(15)) {
                self.last_shared = Some(Instant::now());
                if self.history.sync() {
                    self.publish_history();
                }
            }
            self.poll();
        }
    }

    fn with_model(&self, edit: impl FnOnce(&mut Model)) {
        if let Ok(mut model) = self.model.lock() {
            edit(&mut model);
        }
        self.ctx.request_repaint();
    }

    fn held(&self, key: &str) -> bool {
        self.model.lock().is_ok_and(|m| m.held(key))
    }

    fn fail(&self, error: String) {
        log::warn!("{error}");
        self.with_model(|m| m.error = Some((plain(m, error), Instant::now())));
    }

    /// Whether the topology gives the room a sub, then rear speakers.
    fn satellites(&self, uuid: &str) -> (bool, bool) {
        self.model
            .lock()
            .ok()
            .and_then(|m| {
                m.rooms()
                    .find(|r| r.uuid == uuid)
                    .map(|r| (r.sub, r.surrounds))
            })
            .unwrap_or_default()
    }

    fn surround(&self, address: &str) -> Result<Surround, String> {
        Ok(Surround {
            on: self.client.eq(address, "SurroundEnable")? == 1,
            tv: self.client.eq(address, "SurroundLevel")?,
            music: self.client.eq(address, "MusicSurroundLevel")?,
            full: self.client.eq(address, "SurroundMode")? == 1,
        })
    }

    fn ip_of(&self, uuid: &str) -> Option<String> {
        let model = self.model.lock().ok()?;
        model.rooms().find(|r| r.uuid == uuid).map(|r| r.ip.clone())
    }

    fn poll(&mut self) {
        let now = Instant::now();
        if stale(self.last_topology, Duration::from_secs(8)) && !self.held("topology") {
            match find_topology(
                self.seed.as_deref(),
                &self.model,
                || discover(Duration::from_secs(6)),
                |ip| self.client.topology(ip),
            ) {
                Ok((ip, topology)) => {
                    self.seed = Some(ip);
                    self.last_topology = Some(Instant::now());
                    self.apply_topology(topology);
                }
                Err(error) => {
                    self.seed = None;
                    let mut known = false;
                    self.with_model(|m| known = m.can_poll_groups_after_failure(error));
                    if !known {
                        std::thread::sleep(Duration::from_secs(3));
                        return;
                    }
                    self.last_topology = Some(Instant::now());
                }
            }
        }
        // The reads go out in the background, one thread per group, and
        // come back as a message: commands do not wait for them.
        let due = if self.reading {
            Vec::new()
        } else {
            self.due_groups(now)
        };
        if !due.is_empty() {
            self.reading = true;
            let client = self.client.clone();
            let own = self.own.clone();
            let started = Instant::now();
            std::thread::spawn(move || {
                let client = &client;
                let readings: Vec<(Due, Reading)> = std::thread::scope(|scope| {
                    let handles: Vec<_> = due
                        .into_iter()
                        .map(|due| {
                            scope.spawn(move || {
                                let reading = read_group(client, &due);
                                (due, reading)
                            })
                        })
                        .collect();
                    handles.into_iter().filter_map(|h| h.join().ok()).collect()
                });
                let _ = own.send(Message::Read(started, readings));
            });
        }
        if stale(self.last_favorites, Duration::from_secs(120)) {
            self.refresh_library();
        }
        self.refresh_queue(false);
        self.refresh_cover();
        self.fade_sleepers();
    }

    /// Lowers the volume of a group whose sleep timer ends soon, and
    /// gives each room its volume back once the timer has stopped it.
    fn fade_sleepers(&mut self) {
        let ids: Vec<String> = self
            .sleep_clocks
            .keys()
            .chain(self.fades.keys())
            .cloned()
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();
        for id in ids {
            let Some((playing, volume, rooms, ip)) = self.model.lock().ok().and_then(|m| {
                m.group(&id).map(|g| {
                    (
                        g.playback.sounds(),
                        g.volume,
                        g.rooms
                            .iter()
                            .map(|r| (r.uuid.clone(), r.volume))
                            .collect::<Vec<_>>(),
                        g.coordinator().ip.clone(),
                    )
                })
            }) else {
                self.sleep_clocks.remove(&id);
                self.fades.remove(&id);
                continue;
            };
            let left = self
                .sleep_clocks
                .get(&id)
                .map(|(left, at)| left.saturating_sub(at.elapsed().as_secs() as u32));
            if !playing {
                self.sleep_clocks.remove(&id);
            }
            if let Some(fade) = self.fades.get_mut(&id) {
                fade.observe(volume);
            }
            let step = fade_step(
                self.fades.get(&id),
                left,
                playing,
                volume,
                self.fade_on_sleep,
            );
            match step {
                Step::Wait => {}
                Step::Start => {
                    self.fades.insert(
                        id,
                        Fade {
                            from: volume,
                            last: volume,
                            unconfirmed: None,
                            rooms,
                            dropped: false,
                        },
                    );
                }
                Step::Lower(target) => {
                    let confirmed = self.client.set_group_volume(&ip, target).is_ok();
                    if let Some(fade) = self.fades.get_mut(&id) {
                        fade.unconfirmed = (!confirmed).then_some(target);
                        if confirmed {
                            fade.last = target;
                        }
                    }
                    if confirmed {
                        self.with_model(|m| {
                            m.hold(format!("gvol:{id}"));
                            if let Some(g) = group(m, &id) {
                                g.volume = target;
                            }
                        });
                    }
                }
                Step::Drop => {
                    if let Some(fade) = self.fades.get_mut(&id) {
                        fade.dropped = true;
                    }
                }
                Step::Forget => {
                    self.fades.remove(&id);
                }
                Step::Restore => {
                    let Some(fade) = self.fades.remove(&id) else {
                        continue;
                    };
                    for (uuid, ip, volume) in fade.volumes_to_restore(&self.model, &id) {
                        if self.client.set_volume(&ip, volume).is_ok() {
                            self.with_model(|m| {
                                m.hold(format!("vol:{uuid}"));
                                edit_room(m, uuid, |r| r.volume = volume);
                            });
                        }
                    }
                }
            }
        }
    }

    /// Saves the focused group's cover to a file when it changes: macOS
    /// shows only a file in its Now Playing panel.
    fn refresh_cover(&mut self) {
        let Some(focus) = self.focus.clone() else {
            return;
        };
        let Ok(art) = self
            .model
            .lock()
            .map(|m| m.group(&focus).and_then(|g| g.now.art.clone()))
        else {
            return;
        };
        if art == self.cover_tried {
            return;
        }
        self.cover_tried = art.clone();
        // Downloaded aside: a slow image host must not hold commands up.
        let client = self.client.clone();
        let model = Arc::clone(&self.model);
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let file = art.as_ref().and_then(|url| {
                let bytes = client.fetch(url).ok()?;
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                std::hash::Hash::hash(url, &mut hasher);
                let path = std::env::temp_dir().join(format!(
                    "ondes-cover-{:x}.jpg",
                    std::hash::Hasher::finish(&hasher)
                ));
                std::fs::write(&path, bytes).ok()?;
                Some(path)
            });
            if let Ok(mut m) = model.lock() {
                m.cover = art.zip(file);
            }
            ctx.request_repaint();
        });
    }

    fn apply_topology(&mut self, topology: Vec<TopologyGroup>) {
        // A player's model is read once; one that does not answer is not
        // asked again on every pass.
        for ip in topology
            .iter()
            .flat_map(|g| &g.members)
            .flat_map(|m| &m.players)
        {
            if !self.models.contains_key(ip) {
                let model = self.client.model(ip).unwrap_or_else(|error| {
                    log::warn!("{error}");
                    String::new()
                });
                self.models.insert(ip.clone(), model);
            }
        }
        let models = &self.models;
        let mut applied = false;
        self.with_model(|model| {
            model.set_live(true);
            // Checked once read: a click during the read predicted a newer
            // topology than the one that comes back.
            if model.held("topology") || behind(&topology, &model.moves) {
                return;
            }
            model.moves.clear();
            applied = true;
            let old: HashMap<String, Room> =
                model.rooms().map(|r| (r.uuid.clone(), r.clone())).collect();
            let old_groups: HashMap<String, Group> =
                model.groups.drain(..).map(|g| (g.id.clone(), g)).collect();
            for group in topology {
                let rooms: Vec<Room> = group
                    .members
                    .iter()
                    .map(|m: &Member| {
                        let previous = old.get(&m.uuid);
                        let room_models: Vec<String> = m
                            .players
                            .iter()
                            .filter_map(|ip| models.get(ip).filter(|n| !n.is_empty()).cloned())
                            .collect();
                        Room {
                            uuid: m.uuid.clone(),
                            name: m.name.clone(),
                            ip: m.ip.clone(),
                            speakers: m.speakers,
                            sub: has_sub(m.sub, &room_models),
                            models: room_models,
                            volume: previous.map_or(0, |r| r.volume),
                            mute: previous.is_some_and(|r| r.mute),
                            battery: m.battery,
                            surrounds: m.surrounds,
                        }
                    })
                    .collect();
                if rooms.is_empty() {
                    continue;
                }
                let id = rooms[0].uuid.clone();
                let mut entry = old_groups
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| Group::alone(rooms[0].clone()));
                entry.rooms = rooms;
                model.groups.push(entry);
            }
            model
                .groups
                .sort_by_key(|g| g.coordinator().name.to_lowercase());
            model.status = Status::Ready;
        });
        if !applied {
            self.regroup_soon();
        }
    }

    /// The groups whose state or settings are due for a read: the one on
    /// screen every second, the others every three.
    fn due_groups(&mut self, now: Instant) -> Vec<Due> {
        let groups: Vec<(String, String, Members, bool)> = self
            .model
            .lock()
            .map(|m| {
                m.groups
                    .iter()
                    .map(|g| {
                        let members = g
                            .rooms
                            .iter()
                            .map(|r| (r.uuid.clone(), r.ip.clone()))
                            .collect();
                        let tv = g.now.source == Source::Tv;
                        (g.id.clone(), g.coordinator().ip.clone(), members, tv)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut due = Vec::new();
        for (id, ip, members, tv) in groups {
            let focused = self.focus.as_deref() == Some(id.as_str());
            let every = Duration::from_millis(if focused { 1000 } else { 3000 });
            let light = stale(self.last_light.get(&id).copied(), every);
            if light {
                self.last_light.insert(id.clone(), now);
            }
            let settings_every = Duration::from_secs(if focused { 4 } else { 15 });
            let mut settings = stale(self.last_settings.get(&id).copied(), settings_every);
            if settings {
                self.last_settings.insert(id.clone(), now);
                settings = !self.held(&format!("mode:{id}"));
            }
            if light || settings {
                due.push(Due {
                    known_track: self.tracks.get(&id).cloned(),
                    id,
                    ip,
                    focused,
                    members,
                    light,
                    settings,
                    tv,
                });
            }
        }
        due
    }

    fn apply_reading(&mut self, due: &Due, reading: Reading, started: Instant) {
        let id = due.id.as_str();
        // Taken before a command on this group or one of its rooms ended:
        // it may show the state before. Read again instead.
        let acted = std::iter::once(id)
            .chain(due.members.iter().map(|(uuid, _)| uuid.as_str()))
            .filter_map(|key| self.acted.get(key))
            .max();
        if acted.is_some_and(|at| *at > started) {
            self.last_light.remove(id);
            return;
        }
        if let Some(media) = &reading.media {
            self.media.insert(id.to_string(), media.clone());
        }
        match reading.sleep {
            Some(Some(left)) => {
                self.sleep_clocks.insert(id.to_string(), (left, started));
            }
            Some(None) => {
                self.sleep_clocks.remove(id);
            }
            None => {}
        }
        if let Some(position) = &reading.position {
            self.tracks.insert(id.to_string(), position.uri.clone());
        }
        let media = self.media.get(id).cloned().unwrap_or_default();
        let state_held = self.held(&format!("state:{id}"));
        let group_volume_held = self.held(&format!("gvol:{id}"));
        let at = unix_now();
        let mut heard = Vec::new();
        let mut last_heard = self.last_heard.get(id).cloned();
        let held_rooms: Vec<String> = reading
            .volumes
            .iter()
            .filter(|(uuid, ..)| self.held(&format!("vol:{uuid}")))
            .map(|(uuid, ..)| uuid.clone())
            .collect();
        self.with_model(|model| {
            let Some(group) = group(model, id) else {
                return;
            };
            if let (Some(state), false) = (&reading.state, state_held) {
                group.playback = match state.as_str() {
                    "PLAYING" => Playback::Playing,
                    "PAUSED_PLAYBACK" => Playback::Paused,
                    "TRANSITIONING" => Playback::Loading,
                    _ => Playback::Stopped,
                };
            }
            if let Some(position) = &reading.position {
                let now = now_playing(position, &media, &due.ip);
                // What plays the track again: for one another app plays,
                // its service's address, not the app's session.
                let track = if now.address.is_empty() {
                    &position.uri
                } else {
                    &now.address
                };
                heard = listen(&mut last_heard, group, &now, track, &media.uri, at);
                group.now = now;
            }
            if let (Some(volume), false) = (reading.group_volume, group_volume_held) {
                group.volume = volume;
            }
            for (uuid, volume, mute) in reading.volumes {
                if held_rooms.contains(&uuid) {
                    continue;
                }
                if let Some(room) = group.rooms.iter_mut().find(|r| r.uuid == uuid) {
                    if let Some(v) = volume {
                        room.volume = v;
                    }
                    if let Some(m) = mute {
                        room.mute = m;
                    }
                }
            }
            if let Some(mode) = &reading.mode {
                let (shuffle, repeat) = parse_play_mode(mode);
                group.shuffle = shuffle;
                group.repeat = repeat;
            }
            if let Some(crossfade) = reading.crossfade {
                group.crossfade = crossfade;
            }
            if let Some(sleep) = reading.sleep {
                group.sleep = sleep;
            }
            if !due.tv {
                group.tv_format = None;
            } else if let Some(code) = reading.tv_input {
                group.tv_format = crate::quality::from_tv_input(code);
            }
            let key = format!("track:{id}");
            let current = now_key(group);
            if reading.position.is_some()
                && model
                    .pending
                    .get(&key)
                    .is_some_and(|p| confirms(p, started, &current))
            {
                model.pending.remove(&key);
            }
        });
        if let Some(now) = last_heard {
            self.last_heard.insert(id.to_string(), now);
        }
        self.note(heard);
    }

    /// Keeps what was heard and shows the history again if it changed.
    fn note(&mut self, entries: Vec<history::Entry>) {
        let mut changed = false;
        for entry in entries {
            changed |= self.history.note(entry);
        }
        if changed {
            self.publish_history();
        }
    }

    fn publish_history(&self) {
        let entries = Arc::new(self.history.entries.clone());
        let sharing = self.history.sharing();
        self.with_model(|m| {
            m.history = entries;
            m.sharing = sharing;
        });
    }

    fn refresh_library(&mut self) {
        let Some(seed) = self.seed.clone() else {
            return;
        };
        let started = Instant::now();
        self.last_favorites = Some(started);
        let favorites = self.client.browse(&seed, "FV:2", 500);
        let playlists = self.client.browse(&seed, "SQ:", 500);
        self.with_model(|model| {
            model.library_read = true;
            if let Ok(favorites) = favorites {
                model.favorites = Arc::new(favorites);
                // The heart's change is now the players' own list.
                if model
                    .pending
                    .get("fav")
                    .is_some_and(|p| p.done.is_some_and(|done| done < started))
                {
                    model.pending.remove("fav");
                }
            }
            if let Ok(playlists) = playlists {
                model.playlists = Arc::new(playlists);
            }
        });
    }

    /// Reloads the focused group's queue when its track changed, every
    /// 20 seconds, or when `force`d after an edit.
    fn refresh_queue(&mut self, force: bool) {
        let Some(focus) = self.focus.clone() else {
            return;
        };
        let (ip, track) = match self.model.lock().ok().and_then(|m| {
            m.group(&focus)
                .map(|g| (g.coordinator().ip.clone(), g.now.track))
        }) {
            Some(found) => found,
            None => return,
        };
        let (key, last_track, at) = &self.queue_key;
        let stale =
            force || *key != focus || *last_track != track || stale(*at, Duration::from_secs(20));
        if !stale {
            return;
        }
        let mut result = self.client.browse(&ip, "Q:0", QUEUE_READ);
        if let Ok(items) = &mut result {
            for item in items {
                item.art = item.art.take().map(|art| absolute(&art, &ip));
            }
        }
        // Retry after an edit on the next poll, then at the usual interval.
        let at = (!force || result.is_ok()).then(Instant::now);
        self.queue_key = (focus.clone(), track, at);
        self.with_model(|m| m.set_queue(focus, result));
    }

    fn queue_edited(&mut self, id: &str) {
        self.refresh_queue(true);
        self.with_model(|m| {
            m.pending.remove(&format!("queue:{id}"));
        });
    }

    fn apply(&mut self, command: Command) {
        let edited = match &command {
            Command::Bass(uuid, _)
            | Command::Treble(uuid, _)
            | Command::Loudness(uuid, _)
            | Command::Eq(uuid, ..) => Some(uuid.clone()),
            _ => None,
        };
        let target = target(&command).map(str::to_string);
        let key = pending_key(&command);
        let result = self.execute(command);
        let ended = Instant::now();
        if let Some(target) = &target {
            self.acted.insert(target.clone(), ended);
        }
        match result {
            Ok(()) => self.with_model(|m| {
                if let Some(pending) = key.as_ref().and_then(|k| m.pending.get_mut(k)) {
                    pending.done = Some(ended);
                }
            }),
            Err(error) => {
                // Read the queue before releasing any pending edit.
                self.refresh_queue(true);
                self.with_model(|m| {
                    if let Some(key) = &key {
                        m.pending.remove(key);
                    }
                    if let Some(target) = &target {
                        for kind in ["state", "mode", "vol", "gvol"] {
                            m.holds.remove(&format!("{kind}:{target}"));
                        }
                    }
                    m.holds.remove("topology");
                    if let Some(target) = &target {
                        m.moves.remove(target);
                    }
                    // A setting the player refused: the panel reads the
                    // room's settings again.
                    if let Some(uuid) = &edited {
                        m.audio.remove(uuid);
                    }
                });
                if let Some(target) = &target {
                    self.last_light.remove(target);
                }
                self.last_topology = None;
                self.last_favorites = None;
                self.fail(error);
            }
        }
    }

    fn execute(&mut self, command: Command) -> Result<(), String> {
        let ip = |worker: &Self, uuid: &str| {
            worker.ip_of(uuid).ok_or_else(|| {
                l(
                    "Cette pièce n'est plus sur le réseau.",
                    "This room is no longer on the network.",
                )
                .to_string()
            })
        };
        match command {
            Command::Focus(id) => {
                self.focus = Some(id.clone());
                self.last_light.remove(&id);
                self.last_settings.remove(&id);
            }
            Command::Refresh => {
                self.queue_key.2 = None;
                self.last_topology = None;
                self.last_favorites = None;
                self.last_light.clear();
                self.last_settings.clear();
            }
            Command::Play(id) => {
                let uri = self.media.get(&id).map_or("", |m| m.uri.as_str());
                self.start(&ip(self, &id)?, uri)?;
            }
            Command::Pause(id) => {
                // A radio or a TV input cannot pause; it stops.
                let address = ip(self, &id)?;
                if self.client.transport(&address, "Pause").is_err() {
                    self.client.transport(&address, "Stop")?;
                }
            }
            Command::Next(id) => {
                self.client.transport(&ip(self, &id)?, "Next")?;
                self.last_light.remove(&id);
            }
            Command::Previous(id) => {
                self.client.transport(&ip(self, &id)?, "Previous")?;
                self.last_light.remove(&id);
            }
            Command::Seek(id, seconds) => {
                let target = format!(
                    "{}:{:02}:{:02}",
                    seconds / 3600,
                    seconds / 60 % 60,
                    seconds % 60
                );
                self.client.seek(&ip(self, &id)?, "REL_TIME", &target)?;
            }
            Command::PlayTrack(id, track) => {
                let address = ip(self, &id)?;
                if !self.on_queue(&id) {
                    self.client.set_uri(&address, &queue_uri(&id), "")?;
                    self.media.remove(&id);
                }
                self.client.seek(&address, "TRACK_NR", &track.to_string())?;
                self.start(&address, &queue_uri(&id))?;
                self.last_light.remove(&id);
            }
            Command::PlayMode(id, shuffle, repeat) => {
                let mode = play_mode(shuffle, repeat);
                self.client.set_play_mode(&ip(self, &id)?, mode)?;
            }
            Command::Crossfade(id, on) => {
                self.client.set_crossfade(&ip(self, &id)?, on)?;
            }
            Command::Sleep(id, minutes) => {
                self.client.set_sleep_timer(&ip(self, &id)?, minutes)?;
                self.last_settings.remove(&id);
            }
            Command::Volume(uuid, volume) => {
                self.client.set_volume(&ip(self, &uuid)?, volume)?;
                stop_fade(&mut self.fades, &self.model, &uuid);
            }
            Command::Mute(uuid, mute) => {
                self.client.set_mute(&ip(self, &uuid)?, mute)?;
            }
            Command::GroupVolume(id, volume) => {
                self.client.set_group_volume(&ip(self, &id)?, volume)?;
                stop_fade(&mut self.fades, &self.model, &id);
                // The rooms move with the group; read them back soon.
                self.last_light.remove(&id);
            }
            Command::GroupMute(id, mute) => {
                self.client.set_group_mute(&ip(self, &id)?, mute)?;
            }
            Command::LoadAudio(uuid) => {
                let address = ip(self, &uuid)?;
                // A player answers the sub and surround settings without
                // having them: only the topology and the model tell.
                let (sub, surrounds) = self.satellites(&uuid);
                let audio = Audio {
                    bass: self.client.tone(&address, "GetBass")?,
                    treble: self.client.tone(&address, "GetTreble")?,
                    loudness: self.client.tone(&address, "GetLoudness")? == 1,
                    // Only home-theatre players answer these; a soundbar
                    // alone has no satellites to tell it apart.
                    night: self.client.eq(&address, "NightMode").ok().map(|v| v == 1),
                    dialog: self.client.eq(&address, "DialogLevel").ok().map(|v| v == 1),
                    sub: sub
                        .then(|| self.client.eq(&address, "SubGain").ok())
                        .flatten(),
                    sub_on: sub
                        .then(|| self.client.eq(&address, "SubEnable").ok())
                        .flatten()
                        .map(|v| v == 1),
                    surround: surrounds.then(|| self.surround(&address).ok()).flatten(),
                };
                self.with_model(|m| {
                    m.audio.insert(uuid, audio);
                });
            }
            Command::Bass(uuid, level) => {
                self.client.set_tone(&ip(self, &uuid)?, "Bass", level)?;
            }
            Command::Treble(uuid, level) => {
                self.client.set_tone(&ip(self, &uuid)?, "Treble", level)?;
            }
            Command::Loudness(uuid, on) => {
                self.client.set_loudness(&ip(self, &uuid)?, on)?;
            }
            Command::Eq(uuid, kind, value) => {
                self.client.set_eq(&ip(self, &uuid)?, kind, value)?;
            }
            Command::PlayItem(id, item) => {
                let address = ip(self, &id)?;
                let queue = queue_uri(&id);
                let kind = catalog::playing(&item.uri);
                if kind == Playing::Collection || item.id.starts_with("SQ:") {
                    replace_queue(&self.client, &address, &queue, &item)?;
                } else if kind == Playing::Stream {
                    let load = || self.client.set_uri(&address, &item.uri, &item.metadata);
                    or_again(load(), load)?;
                } else {
                    let after = self.playing_track(&id);
                    let added = self
                        .client
                        .enqueue(&address, &item.uri, &item.metadata, after)?;
                    if after.is_none() {
                        self.client.set_uri(&address, &queue, "")?;
                    }
                    self.client
                        .seek(&address, "TRACK_NR", &added.first.to_string())?;
                }
                self.start(&address, &item.uri)?;
                self.last_light.remove(&id);
                self.media.remove(&id);
                self.refresh_queue(true);
            }
            Command::Enqueue(id, item, next) => {
                let after = if next { self.playing_track(&id) } else { None };
                self.client
                    .enqueue(&ip(self, &id)?, &item.uri, &item.metadata, after)?;
                self.queue_edited(&id);
            }
            Command::Join(uuid, coordinator) => {
                self.regroup_soon();
                self.join(&ip(self, &uuid)?, &coordinator)?;
            }
            Command::Leave(uuid) => {
                self.regroup_soon();
                self.client.leave(&ip(self, &uuid)?)?;
            }
            Command::Transfer(id, to, others) => self.transfer(&id, &to, &others)?,
            Command::RemoveTrack(id, track) => {
                self.client.remove_from_queue(&ip(self, &id)?, track)?;
                self.queue_edited(&id);
            }
            Command::MoveTrack(id, track, before) => {
                self.client.move_in_queue(&ip(self, &id)?, track, before)?;
                self.queue_edited(&id);
            }
            Command::SaveQueue(id, title) => {
                self.client.save_queue(&ip(self, &id)?, &title)?;
                // The playlists are read again on the next pass.
                self.last_favorites = None;
            }
            Command::ClearQueue(id) => {
                self.client.clear_queue(&ip(self, &id)?)?;
                self.queue_edited(&id);
            }
            Command::AddFavorite(id, item) => {
                self.client
                    .add_favorite(&ip(self, &id)?, &catalog::favorite(&item))?;
                self.last_favorites = None;
            }
            Command::RemoveFavorite(id, favorite) => {
                self.client.remove_favorite(&ip(self, &id)?, &favorite)?;
                self.last_favorites = None;
            }
            Command::RenameRoom(uuid, from, to) => {
                self.client.rename_room(&ip(self, &uuid)?, &to)?;
                self.history.renamed(unix_now(), &from, &to);
                self.publish_history();
                self.last_topology = None;
            }
            Command::ClearHistory(everywhere) => {
                self.history.clear(everywhere);
                self.publish_history();
            }
            Command::ForgetHeard(entry) => {
                self.history.forget(&entry);
                self.publish_history();
            }
            Command::KeepHistory(days) => {
                self.history.keep(days);
                self.publish_history();
            }
            Command::ShareHistory(on) => {
                let folder = history::icloud_folder().filter(|_| on);
                // The Mac's name is asked for only when there is a folder to share.
                let mac = folder
                    .as_ref()
                    .map(|_| history::mac_name())
                    .unwrap_or_default();
                self.history.share(folder, &mac);
                self.last_shared = Some(Instant::now());
                self.publish_history();
            }
            Command::FadeOnSleep(on) => self.fade_on_sleep = on,
        }
        Ok(())
    }

    /// Reads the topology again two seconds from now rather than at
    /// once, when Sonos has not regrouped yet.
    fn regroup_soon(&mut self) {
        self.last_topology = Some(Instant::now() - Duration::from_secs(6));
    }

    fn join(&self, address: &str, coordinator: &str) -> Result<(), String> {
        let join = || self.client.join(address, coordinator);
        or_again(join(), join).map_err(|e| {
            step_refused(
                e,
                l(
                    "Sonos n'a pas ajouté la pièce au groupe. Réessayez dans un instant.",
                    "Sonos did not add the room to the group. Try again in a moment.",
                ),
            )
        })
    }

    fn start(&self, address: &str, uri: &str) -> Result<(), String> {
        start(uri, |action| self.client.transport(address, action))
    }

    /// Whether the group's player was last read playing its own queue.
    fn on_queue(&self, id: &str) -> bool {
        self.media.get(id).is_some_and(|m| m.uri == queue_uri(id))
    }

    /// The room joins the group, takes it over with its queue and place,
    /// then the group's other rooms leave it.
    fn transfer(&mut self, id: &str, to: &str, others: &[String]) -> Result<(), String> {
        let gone = |worker: &Self, uuid: &str| {
            worker.ip_of(uuid).ok_or_else(|| {
                l(
                    "Cette pièce n'est plus sur le réseau.",
                    "This room is no longer on the network.",
                )
                .to_string()
            })
        };
        let from = gone(self, id)?;
        let target = gone(self, to)?;
        self.regroup_soon();
        if !others.iter().any(|uuid| uuid == to) {
            self.join(&target, id)?;
        }
        // The coordinator takes a moment to count the room in.
        let mut handed = Err(String::new());
        for _ in 0..6 {
            std::thread::sleep(Duration::from_millis(600));
            handed = self.client.hand_over(&from, to);
            // Without an answer, the group may have been handed over.
            if handed.as_ref().err().and_then(|e| refusal(e)).is_none() {
                break;
            }
        }
        handed?;
        for uuid in others.iter().filter(|uuid| *uuid != to) {
            self.client.leave(&gone(self, uuid)?)?;
        }
        Ok(())
    }

    /// The queue's track playing in a group, when the group plays its
    /// queue: what comes next goes in after it.
    fn playing_track(&self, id: &str) -> Option<u32> {
        if !self.on_queue(id) {
            return None;
        }
        let model = self.model.lock().ok()?;
        model.group(id).map(|g| g.now.track).filter(|t| *t > 0)
    }
}

/// What a group's new reading adds to the history, while it plays.
/// Compared with the song last read playing, not with the reading just
/// before: a song first read while the player still loads it counts at
/// the next reading, once it plays.
fn listen(
    last_heard: &mut Option<NowPlaying>,
    group: &Group,
    now: &NowPlaying,
    track: &str,
    media: &str,
    at: i64,
) -> Vec<history::Entry> {
    if group.playback != Playback::Playing {
        return Vec::new();
    }
    let before = last_heard.as_ref().unwrap_or(&group.now);
    let heard = history::heard(&group.room_list(), before, now, track, media, at);
    *last_heard = Some(now.clone());
    heard
}

/// What a command changes, shown before the players answer: the value
/// it sets, held against readings for a while, or the action marked
/// pending until a reading confirms it. Returns whether the demo can
/// skip its reply because the transfer already happened.
fn predict(model: &mut Model, command: &Command) -> bool {
    match command {
        Command::ForgetHeard(entry) => {
            let left = model.history.iter().filter(|e| *e != entry).cloned();
            model.history = Arc::new(left.collect());
        }
        Command::Play(id) => {
            model.hold(format!("state:{id}"));
            set_playback(model, id, Playback::Playing);
        }
        Command::Pause(id) => {
            model.hold(format!("state:{id}"));
            set_playback(model, id, Playback::Paused);
        }
        Command::Next(id) | Command::Previous(id) | Command::PlayTrack(id, _) => {
            model.ask(format!("track:{id}"), id, None);
        }
        Command::PlayItem(id, item) => {
            model.ask(format!("track:{id}"), id, Some(item.clone()));
        }
        Command::Seek(id, seconds) => {
            if let Some(g) = group(model, id) {
                g.now.elapsed = Some(*seconds);
                g.now.sampled = Instant::now();
            }
        }
        Command::PlayMode(id, shuffle, repeat) => {
            model.hold(format!("mode:{id}"));
            if let Some(g) = group(model, id) {
                g.shuffle = *shuffle;
                g.repeat = *repeat;
            }
        }
        Command::Crossfade(id, on) => {
            model.hold(format!("mode:{id}"));
            if let Some(g) = group(model, id) {
                g.crossfade = *on;
            }
        }
        Command::Volume(uuid, volume) => {
            model.hold(format!("vol:{uuid}"));
            edit_room(model, uuid, |r| r.volume = *volume);
        }
        Command::Mute(uuid, mute) => {
            model.hold(format!("vol:{uuid}"));
            edit_room(model, uuid, |r| r.mute = *mute);
        }
        Command::GroupVolume(id, volume) => {
            model.hold(format!("gvol:{id}"));
            if let Some(g) = group(model, id) {
                g.volume = *volume;
            }
        }
        Command::GroupMute(id, mute) => {
            let rooms: Vec<String> = model
                .group(id)
                .map(|g| g.rooms.iter().map(|r| r.uuid.clone()).collect())
                .unwrap_or_default();
            for uuid in rooms {
                model.hold(format!("vol:{uuid}"));
                edit_room(model, &uuid, |r| r.mute = *mute);
            }
        }
        Command::Bass(uuid, level) => edit_audio(model, uuid, |a| a.bass = *level),
        Command::Treble(uuid, level) => edit_audio(model, uuid, |a| a.treble = *level),
        Command::Loudness(uuid, on) => edit_audio(model, uuid, |a| a.loudness = *on),
        Command::Eq(uuid, kind, value) => edit_audio(model, uuid, |a| {
            let on = *value == 1;
            match (*kind, a.surround.as_mut()) {
                ("NightMode", _) => a.night = Some(on),
                ("DialogLevel", _) => a.dialog = Some(on),
                ("SubGain", _) => a.sub = Some(*value),
                ("SubEnable", _) => a.sub_on = Some(on),
                ("SurroundEnable", Some(s)) => s.on = on,
                ("SurroundLevel", Some(s)) => s.tv = *value,
                ("MusicSurroundLevel", Some(s)) => s.music = *value,
                ("SurroundMode", Some(s)) => s.full = on,
                _ => {}
            }
        }),
        Command::RenameRoom(uuid, _, to) => {
            model.hold("topology".to_string());
            edit_room(model, uuid, |r| r.name = to.clone());
        }
        Command::Transfer(id, to, _) => {
            model.hold("topology".to_string());
            if !model.leads_group(to) {
                model.transfer(id, to);
                return true;
            }
        }
        Command::Join(uuid, coordinator) => predict_move(model, uuid, Some(coordinator)),
        Command::Leave(uuid) => predict_move(model, uuid, None),
        Command::Enqueue(id, ..) | Command::RemoveTrack(id, _) => {
            model.ask(format!("queue:{id}"), id, None);
        }
        Command::MoveTrack(id, track, before) => {
            model.ask(format!("queue:{id}"), id, None);
            if model.queue.0 == *id {
                move_track(Arc::make_mut(&mut model.queue.1), *track, *before);
            }
        }
        Command::ClearQueue(id) => {
            model.ask(format!("queue:{id}"), id, None);
            if model.queue.0 == *id {
                model.queue.1 = Arc::default();
            }
        }
        Command::AddFavorite(id, item) => {
            model.ask("fav".into(), id, None);
            // No id until the players list it: the heart shows it kept.
            Arc::make_mut(&mut model.favorites).push(Item {
                id: String::new(),
                ..item.clone()
            });
        }
        Command::RemoveFavorite(id, favorite) => {
            model.ask("fav".into(), id, None);
            Arc::make_mut(&mut model.favorites).retain(|f| f.id != *favorite);
        }
        _ => {}
    }
    false
}

/// The group or room a command acts on.
fn target(command: &Command) -> Option<&str> {
    match command {
        Command::Play(id)
        | Command::Pause(id)
        | Command::Next(id)
        | Command::Previous(id)
        | Command::Seek(id, _)
        | Command::PlayTrack(id, _)
        | Command::PlayMode(id, ..)
        | Command::Crossfade(id, _)
        | Command::Sleep(id, _)
        | Command::Volume(id, _)
        | Command::Mute(id, _)
        | Command::GroupVolume(id, _)
        | Command::GroupMute(id, _)
        | Command::PlayItem(id, _)
        | Command::Enqueue(id, ..)
        | Command::Join(id, _)
        | Command::Leave(id)
        | Command::RemoveTrack(id, _)
        | Command::MoveTrack(id, ..)
        | Command::SaveQueue(id, _)
        | Command::ClearQueue(id) => Some(id),
        _ => None,
    }
}

/// The pending action a command marks, if it marks one.
fn pending_key(command: &Command) -> Option<String> {
    match command {
        Command::Next(id)
        | Command::Previous(id)
        | Command::PlayTrack(id, _)
        | Command::PlayItem(id, _) => Some(format!("track:{id}")),
        Command::Enqueue(id, ..)
        | Command::RemoveTrack(id, _)
        | Command::MoveTrack(id, ..)
        | Command::ClearQueue(id) => Some(format!("queue:{id}")),
        Command::AddFavorite(..) | Command::RemoveFavorite(..) => Some("fav".into()),
        _ => None,
    }
}

/// Whether a reading confirms a track change: taken after the player
/// accepted it, and showing another track, or taken long enough after
/// that the player has caught up (playing again what played is no
/// change to see).
fn confirms(pending: &Pending, started: Instant, current: &str) -> bool {
    pending
        .done
        .is_some_and(|done| started > done && (current != pending.before || started >= done + HOLD))
}

/// Moves a queued track (from 1) before the one at `before`, as Sonos
/// does, so the list shows the new order before the queue is read again.
pub fn move_track<T>(list: &mut Vec<T>, track: u32, before: u32) {
    let Some(from) = (track as usize).checked_sub(1).filter(|f| *f < list.len()) else {
        return;
    };
    let item = list.remove(from);
    let to = (before as usize).saturating_sub(1);
    let to = if to > from { to - 1 } else { to };
    list.insert(to.min(list.len()), item);
}

/// Whether `every` has passed since `at`, or there was no `at`.
/// How many queued tracks are read: a longer queue is cut there.
pub const QUEUE_READ: u32 = 1000;

/// Tries `again` once, a moment later, when the player declined: it often
/// takes then what it just refused. Without an answer it may have acted,
/// so nothing is sent twice.
fn or_again(
    first: Result<(), String>,
    again: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    match first {
        Err(error) if refusal(&error).is_some() => {
            log::info!("{error}");
            std::thread::sleep(Duration::from_millis(600));
            again()
        }
        other => other,
    }
}

/// Loads a queue with an album or a playlist alone. The old tracks leave
/// once the new ones are in: when a service refuses the album, the queue
/// stays as it was.
fn replace_queue(client: &Client, ip: &str, queue: &str, item: &Item) -> Result<(), String> {
    let added = client.enqueue(ip, &item.uri, &item.metadata, None)?;
    // Loading the queue again would start its old track over.
    let _ = client.transport(ip, "Stop");
    client.set_uri(ip, queue, "")?;
    if added.before == 0 {
        return Ok(());
    }
    let mode = client.play_mode(ip)?;
    if !parse_play_mode(&mode).0 {
        return client.remove_first(ip, added.before);
    }
    // Shuffle scatters the old tracks among the new ones. In order, they
    // come first again.
    client.set_play_mode(ip, "NORMAL")?;
    let dropped = client.remove_first(ip, added.before).and_then(|()| {
        // Shuffle starts from the current track: any of them, not always
        // the album's first.
        let micros = std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0, |since| since.subsec_micros());
        let any = micros % added.count.max(1) + 1;
        client.seek(ip, "TRACK_NR", &any.to_string())
    });
    client.set_play_mode(ip, &mode)?;
    dropped
}

/// Starts `uri`, which the player has loaded. A radio refused with code
/// 701 stays refused until it is stopped. A queue is never stopped: that
/// sends it back to its first track.
fn start(uri: &str, send: impl Fn(&str) -> Result<(), String>) -> Result<(), String> {
    let first = send("Play");
    let stuck = first.as_ref().is_err_and(|e| refusal(e) == Some(701));
    if stuck && catalog::playing(uri) == Playing::Stream {
        let _ = send("Stop");
    }
    or_again(first, || send("Play"))
}

/// An error as the window says it. One that names a room's address comes
/// straight from its player; the others are already written for people.
fn plain(model: &Model, error: String) -> String {
    let room_at = |word: &str| model.rooms().find(|r| word.trim_end_matches(':') == r.ip);
    let Some(room) = error.split(' ').find_map(room_at) else {
        return error;
    };
    let name = &room.name;
    let action = error.split(' ').next().unwrap_or_default();
    let (fr, en) = match (action, refusal(&error)) {
        (_, None) => (
            format!("«\u{a0}{name}\u{a0}» n'a pas répondu."),
            format!("“{name}” did not answer."),
        ),
        ("Next", Some(711)) => (
            "Pas de titre suivant dans la file.".into(),
            "No next track in the queue.".into(),
        ),
        ("Previous", Some(711)) => (
            "Pas de titre précédent dans la file.".into(),
            "No previous track in the queue.".into(),
        ),
        ("Play" | "SetAVTransportURI", _) => (
            format!("La lecture n'a pas démarré dans «\u{a0}{name}\u{a0}»."),
            format!("Playback did not start in “{name}”."),
        ),
        ("AddURIToQueue", _) => (
            "Ajout refusé : ce contenu n'est peut-être plus disponible.".into(),
            "Not added: this may no longer be available.".into(),
        ),
        (_, Some(701 | 712)) => (
            format!("Impossible avec ce qui joue dans «\u{a0}{name}\u{a0}»."),
            format!("Not possible with what “{name}” is playing."),
        ),
        _ => (
            format!("Sonos a refusé cette action dans «\u{a0}{name}\u{a0}»."),
            format!("Sonos declined this action in “{name}”."),
        ),
    };
    match crate::i18n::lang() {
        Lang::Fr => fr,
        Lang::En => en,
    }
}

/// A refused step becomes `plain`; other errors stay as they are.
fn step_refused(error: String, plain: &str) -> String {
    if refusal(&error).is_some() {
        log::info!("{error}");
        plain.to_string()
    } else {
        error
    }
}

fn find_topology(
    seed: Option<&str>,
    model: &Mutex<Model>,
    search: impl FnOnce() -> Result<String, String>,
    read: impl Fn(&str) -> Result<Vec<TopologyGroup>, String> + Sync,
) -> Result<(String, Vec<TopologyGroup>), String> {
    if let Some(ip) = seed {
        match read(ip) {
            Ok(groups) => return Ok((ip.to_owned(), groups)),
            Err(error) => log::warn!("{error}"),
        }
    }

    // After a network interruption, direct calls can work even when
    // multicast discovery gets no replies.
    let addresses = model
        .lock()
        .map(|m| {
            m.rooms()
                .filter(|room| Some(room.ip.as_str()) != seed)
                .map(|room| room.ip.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let known = std::thread::scope(|scope| {
        let read = &read;
        let calls: Vec<_> = addresses
            .into_iter()
            .map(|ip| scope.spawn(move || read(&ip).ok().map(|groups| (ip, groups))))
            .collect();
        calls
            .into_iter()
            .find_map(|call| call.join().ok().flatten())
    });
    if let Some(found) = known {
        return Ok(found);
    }

    let ip = search()?;
    let groups = read(&ip)?;
    Ok((ip, groups))
}

fn stale(at: Option<Instant>, every: Duration) -> bool {
    at.is_none_or(|t| t.elapsed() > every)
}

fn group<'a>(model: &'a mut Model, id: &str) -> Option<&'a mut Group> {
    model.groups.iter_mut().find(|g| g.id == id)
}

fn set_playback(model: &mut Model, id: &str, playback: Playback) {
    if let Some(g) = group(model, id) {
        // Keep the clock where it is when pausing.
        if g.playback == Playback::Playing && playback != Playback::Playing {
            g.now.elapsed = g
                .now
                .elapsed
                .map(|e| e + g.now.sampled.elapsed().as_secs() as u32);
        }
        g.now.sampled = Instant::now();
        g.playback = playback;
    }
}

fn edit_room(model: &mut Model, uuid: &str, edit: impl FnOnce(&mut Room)) {
    if let Some(room) = model
        .groups
        .iter_mut()
        .flat_map(|g| g.rooms.iter_mut())
        .find(|r| r.uuid == uuid)
    {
        edit(room);
    }
}

/// A sub paired to the room, or one wired to a Sonos Amp, which the
/// topology does not list: SoCo's rule.
fn has_sub(paired: bool, models: &[String]) -> bool {
    paired || models.iter().any(|model| model == "Amp")
}

fn edit_audio(model: &mut Model, uuid: &str, edit: impl FnOnce(&mut Audio)) {
    edit(model.audio.entry(uuid.to_string()).or_default());
}

/// Moves a room into a group, or into a group of its own, before the
/// players confirm it.
fn predict_move(model: &mut Model, uuid: &str, into: Option<&str>) {
    model.hold("topology".to_string());
    model.moves.insert(
        uuid.to_string(),
        (into.unwrap_or(uuid).to_string(), Instant::now()),
    );
    // Only the players know which room will lead the group left behind.
    if !model.leads_group(uuid) {
        model.move_room(uuid, into);
    }
}

/// Whether a topology read still shows a room just moved outside the
/// group it was sent to: the players have not caught up with it yet.
fn behind(topology: &[TopologyGroup], moves: &HashMap<String, (String, Instant)>) -> bool {
    moves.iter().any(|(uuid, (into, at))| {
        at.elapsed() < PENDING_LIMIT
            && !topology.iter().any(|g| {
                g.members.first().is_some_and(|c| c.uuid == *into)
                    && g.members.iter().any(|m| m.uuid == *uuid)
            })
    })
}

impl Model {
    fn take_room(&mut self, uuid: &str) -> Option<Room> {
        let (group, at) = self.groups.iter_mut().find_map(|group| {
            let at = group.rooms.iter().position(|r| r.uuid == uuid)?;
            Some((group, at))
        })?;
        let room = group.rooms.remove(at);
        if group.rooms.is_empty() {
            self.groups.retain(|g| !g.rooms.is_empty());
        } else if group.id == uuid {
            // The demo lets the next room take over.
            group.id = group.rooms[0].uuid.clone();
        }
        Some(room)
    }

    pub(crate) fn move_room(&mut self, uuid: &str, into: Option<&str>) {
        let Some(room) = self.take_room(uuid) else {
            return;
        };
        match into.and_then(|id| group(self, id)) {
            Some(group) => group.rooms.push(room),
            None => self.groups.push(Group::alone(room)),
        }
    }

    /// The destination takes the music. The other rooms each stand alone.
    pub(crate) fn transfer(&mut self, id: &str, to: &str) {
        let Some(source) = self.group(id).cloned() else {
            return;
        };
        let Some(room) = self.take_room(to) else {
            return;
        };
        self.groups.retain(|g| g.id != id);
        for left in source.rooms.iter().filter(|r| r.uuid != to) {
            self.groups.push(Group::alone(left.clone()));
        }
        self.groups.push(Group {
            id: to.to_string(),
            volume: room.volume,
            rooms: vec![room],
            sleep: None,
            ..source
        });
    }
}

/// Each room of a group, by UUID and address.
type Members = Vec<(String, String)>;

/// A group to read on this pass, with what the read needs to know.
struct Due {
    id: String,
    ip: String,
    focused: bool,
    /// Every room's UUID and address: each room's level shows in the
    /// house list, so every group reads them.
    members: Members,
    known_track: Option<String>,
    light: bool,
    settings: bool,
    /// It plays the TV: its soundbar says what the TV sends.
    tv: bool,
}

/// What a group's players answered; a failed call leaves its field empty.
#[derive(Default)]
struct Reading {
    state: Option<String>,
    position: Option<Position>,
    media: Option<Media>,
    group_volume: Option<u8>,
    volumes: Vec<(String, Option<u8>, Option<bool>)>,
    mode: Option<String>,
    crossfade: Option<bool>,
    sleep: Option<Option<u32>>,
    /// The soundbar's code for what the TV sends.
    tv_input: Option<u32>,
}

impl Reading {
    /// Whether the player answered at all.
    fn reached(&self) -> bool {
        self.state.is_some()
            || self.position.is_some()
            || self.group_volume.is_some()
            || self.mode.is_some()
    }
}

/// Whether the media must be read again: the track address changed, or
/// it could not be read.
fn track_changed(track: Option<&str>, known: Option<&str>) -> bool {
    track.is_none_or(|track| known != Some(track))
}

/// Reads a group without touching the model, so groups read in parallel.
fn read_group(client: &Client, due: &Due) -> Reading {
    let mut reading = Reading::default();
    if due.light {
        reading.state = client.transport_state(&due.ip).ok();
        reading.position = client.position(&due.ip).ok();
        let track = reading.position.as_ref().map(|p| p.uri.as_str());
        if due.focused || track_changed(track, due.known_track.as_deref()) {
            reading.media = client.media(&due.ip).ok();
        }
        reading.group_volume = client.group_volume(&due.ip).ok();
        reading.volumes = due
            .members
            .iter()
            .map(|(uuid, ip)| (uuid.clone(), client.volume(ip).ok(), client.mute(ip).ok()))
            .collect();
    }
    if due.settings {
        reading.mode = client.play_mode(&due.ip).ok();
        reading.crossfade = client.crossfade(&due.ip).ok();
        reading.sleep = client.sleep_timer(&due.ip).ok();
        if due.tv {
            reading.tv_input = client.tv_input(&due.ip).ok();
        }
    }
    reading
}

/// Keeps only the last volume of each room and group in a batch, so a
/// slider dragged quickly sends one value, not thirty.
fn coalesce(batch: Vec<Command>) -> Vec<Command> {
    let mut seen = std::collections::HashSet::new();
    let mut kept: Vec<Command> = batch
        .into_iter()
        .rev()
        .filter(|command| match command {
            Command::Volume(uuid, _) => seen.insert(format!("vol:{uuid}")),
            Command::GroupVolume(id, _) => seen.insert(format!("gvol:{id}")),
            Command::Bass(uuid, _) => seen.insert(format!("bass:{uuid}")),
            Command::Treble(uuid, _) => seen.insert(format!("treble:{uuid}")),
            Command::Eq(uuid, kind, _) => seen.insert(format!("eq:{uuid}:{kind}")),
            // The settings tab asks every frame until the answer arrives.
            Command::LoadAudio(uuid) => seen.insert(format!("audio:{uuid}")),
            _ => true,
        })
        .collect();
    kept.reverse();
    kept
}

fn absolute(art: &str, ip: &str) -> String {
    if art.starts_with('/') {
        format!("http://{ip}:1400{art}")
    } else {
        art.to_string()
    }
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// A music service's name, from the `sid` of an address.
pub fn service(uri: &str) -> Option<&'static str> {
    let sid = uri.split("sid=").nth(1)?.split('&').next()?;
    Some(match sid {
        "9" => "Spotify",
        "31" => "Qobuz",
        "204" => "Apple Music",
        "2" => "Deezer",
        "160" => "SoundCloud",
        "284" => "YouTube Music",
        "254" | "333" => "TuneIn",
        "303" => "Sonos Radio",
        "585" => "Radio France",
        _ => return None,
    })
}

/// The address of a group's own queue.
fn queue_uri(id: &str) -> String {
    format!("x-rincon-queue:{id}#0")
}

fn source(media_uri: &str, track_uri: &str) -> Source {
    let uri = if media_uri.is_empty() {
        track_uri
    } else {
        media_uri
    };
    if uri.is_empty() {
        Source::Nothing
    } else if uri.starts_with("x-sonos-htastream:") {
        Source::Tv
    } else if uri.starts_with("x-rincon-stream:") {
        Source::LineIn
    } else if uri.starts_with("x-sonos-vli:") {
        if uri.contains("airplay") {
            Source::Connect("AirPlay")
        } else if uri.contains("spotify") {
            Source::Connect("Spotify Connect")
        } else {
            Source::Connect(l("une autre app", "another app"))
        }
    } else if uri.starts_with("x-rincon-queue:") {
        Source::Queue
    } else if catalog::playing(uri) == Playing::Stream {
        Source::Radio
    } else {
        Source::Queue
    }
}

fn now_playing(position: &crate::sonos::Position, media: &Media, ip: &str) -> NowPlaying {
    let source = source(&media.uri, &position.uri);
    let mut now = NowPlaying {
        title: position.title.clone(),
        subtitle: position.artist.clone(),
        album: position.album.clone(),
        art: position.art.as_deref().map(|a| absolute(a, ip)),
        duration: position.duration.filter(|d| *d > 0),
        elapsed: position.elapsed,
        sampled: Instant::now(),
        service: service(&position.uri).or_else(|| service(&media.uri)),
        source: source.clone(),
        uri: position.uri.clone(),
        address: match source {
            Source::Radio if !media.uri.is_empty() => media.uri.clone(),
            Source::Radio | Source::Queue => position.uri.clone(),
            Source::Connect(_) if catalog::service_id(&position.res).is_some() => {
                position.res.clone()
            }
            _ => String::new(),
        },
        track: position.track,
        quality: crate::quality::from_stream_info(
            &position.stream_info,
            position.res.contains("spotify") || position.uri.contains("spotify"),
        ),
    };
    match source {
        Source::Radio => {
            // A radio's track title is often its stream's file name
            // ("fip-hifi.aac"); the station's own name reads better.
            let stream = position.stream_content.trim();
            let looks_like_file = |s: &str| !s.contains(' ') && s.contains('.');
            // The player's own states while it connects ("ZPSTR_BUFFERING").
            let stream = if stream.starts_with("ZPSTR_") {
                ""
            } else {
                stream
            };
            if !media.title.is_empty() {
                now.title = media.title.clone();
            }
            if now.art.is_none() {
                now.art = media.art.as_deref().map(|a| absolute(a, ip));
            }
            now.subtitle = if stream.is_empty() || looks_like_file(stream) {
                String::new()
            } else {
                stream.to_string()
            };
            now.album.clear();
        }
        Source::Tv => {
            now.title = l("Télévision", "TV").into();
            now.subtitle = l("Entrée audio de la télé", "TV audio input").into();
        }
        Source::LineIn => {
            now.title = l("Entrée ligne", "Line in").into();
            now.subtitle.clear();
        }
        Source::Nothing => {
            now.title.clear();
            now.subtitle.clear();
        }
        Source::Queue | Source::Connect(_) => {}
    }
    now
}

pub fn play_mode(shuffle: bool, repeat: Repeat) -> &'static str {
    match (shuffle, repeat) {
        (false, Repeat::Off) => "NORMAL",
        (false, Repeat::All) => "REPEAT_ALL",
        (false, Repeat::One) => "REPEAT_ONE",
        (true, Repeat::Off) => "SHUFFLE_NOREPEAT",
        (true, Repeat::All) => "SHUFFLE",
        (true, Repeat::One) => "SHUFFLE_REPEAT_ONE",
    }
}

fn parse_play_mode(mode: &str) -> (bool, Repeat) {
    match mode {
        "REPEAT_ALL" => (false, Repeat::All),
        "REPEAT_ONE" => (false, Repeat::One),
        "SHUFFLE_NOREPEAT" => (true, Repeat::Off),
        "SHUFFLE" => (true, Repeat::All),
        "SHUFFLE_REPEAT_ONE" => (true, Repeat::One),
        _ => (false, Repeat::Off),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_means_never_set_or_old() {
        assert!(stale(None, Duration::from_secs(1)));
        assert!(!stale(Some(Instant::now()), Duration::from_secs(60)));
        assert!(stale(
            Some(Instant::now() - Duration::from_secs(5)),
            Duration::from_secs(1)
        ));
    }

    #[test]
    fn only_a_queue_or_another_app_steps() {
        assert!(Source::Queue.steps() && Source::Connect("AirPlay").steps());
        assert!(!Source::Radio.steps() && !Source::Tv.steps() && !Source::Nothing.steps());
    }

    #[test]
    fn streams_of_every_kind_are_radio() {
        assert_eq!(source("x-sonosapi-hls-static:abc", ""), Source::Radio);
        assert_eq!(source("x-sonosapi-stream:s1", ""), Source::Radio);
        assert_eq!(source("x-rincon-queue:RINCON_1#0", ""), Source::Queue);
    }

    #[test]
    fn a_room_says_what_it_is_made_of() {
        let room = |models: &[&str]| Room {
            uuid: "r".into(),
            name: "Salon".into(),
            ip: String::new(),
            speakers: models.len(),
            models: models.iter().map(|m| (*m).to_string()).collect(),
            volume: 0,
            mute: false,
            battery: None,
            sub: false,
            surrounds: false,
        };
        assert_eq!(room(&["Era 100", "Era 100"]).makeup(), "2 × Era 100");
        assert_eq!(room(&["Beam", "Sub Mini"]).makeup(), "Beam + Sub Mini");
        assert_eq!(
            room(&["Arc", "Sub", "One SL", "One SL"]).makeup(),
            "Arc + Sub + 2 × One SL"
        );
        assert_eq!(room(&[]).makeup(), "");
    }

    fn one_group() -> Model {
        let room = Room {
            uuid: "g".into(),
            name: "Bureau".into(),
            ip: "10.0.0.2".into(),
            speakers: 1,
            models: Vec::new(),
            volume: 20,
            mute: false,
            battery: None,
            sub: false,
            surrounds: false,
        };
        let mut model = Model::default();
        let mut group = Group::alone(room);
        group.playback = Playback::Paused;
        group.now.title = "Avant".into();
        group.now.uri = "x-file-cifs://avant".into();
        group.now.address = "x-file-cifs://avant".into();
        model.groups.push(group);
        model
    }

    #[test]
    fn out_of_reach_players_take_no_command_but_the_history_still_does() {
        let mut model = one_group();
        model.set_live(false);
        assert!(!model.live());
        assert!(!model.accepts(&Command::Play("g".into())));
        assert!(!model.accepts(&Command::Volume("g".into(), 10)));
        assert!(model.accepts(&Command::ClearHistory(false)));
        assert!(model.accepts(&Command::Refresh));
        let since = model.offline;
        // Still out of reach: it keeps the time it went.
        model.set_live(false);
        assert_eq!(model.offline, since);
        model.set_live(true);
        assert!(model.accepts(&Command::Play("g".into())));
    }

    #[test]
    fn a_reading_with_no_answer_did_not_reach_the_player() {
        assert!(!Reading::default().reached());
        let reading = Reading {
            state: Some("PLAYING".into()),
            ..Reading::default()
        };
        assert!(reading.reached());
    }

    #[test]
    fn a_click_shows_at_once() {
        let mut model = one_group();
        predict(&mut model, &Command::Play("g".into()));
        assert_eq!(model.groups[0].playback, Playback::Playing);
        assert!(model.held("state:g"));
        predict(&mut model, &Command::Pause("g".into()));
        assert_eq!(model.groups[0].playback, Playback::Paused);
    }

    #[test]
    fn an_amp_has_a_sub_the_topology_does_not_list() {
        assert!(has_sub(false, &["Amp".to_string()]));
        assert!(has_sub(
            true,
            &["Arc Ultra".to_string(), "Sub 4".to_string()]
        ));
        assert!(!has_sub(
            false,
            &["Era 100".to_string(), "Era 100".to_string()]
        ));
    }

    #[test]
    fn a_sound_setting_shows_at_once() {
        let mut model = Model::default();
        model.audio.insert(
            "salon".into(),
            Audio {
                surround: Some(Surround::default()),
                ..Audio::default()
            },
        );
        for (kind, value) in [
            ("NightMode", 1),
            ("DialogLevel", 1),
            ("SubGain", -4),
            ("SubEnable", 0),
            ("SurroundEnable", 1),
            ("SurroundLevel", 3),
            ("MusicSurroundLevel", -2),
            ("SurroundMode", 1),
        ] {
            predict(&mut model, &Command::Eq("salon".into(), kind, value));
        }
        let audio = &model.audio["salon"];
        assert_eq!(audio.night, Some(true));
        assert_eq!(audio.dialog, Some(true));
        assert_eq!(audio.sub, Some(-4));
        assert_eq!(audio.sub_on, Some(false));
        assert_eq!(
            audio.surround,
            Some(Surround {
                on: true,
                tv: 3,
                music: -2,
                full: true
            })
        );
    }

    #[test]
    fn a_chosen_item_shows_until_the_players_play_it() {
        let mut model = one_group();
        let item = Item {
            title: "Après".into(),
            artist: "Quelqu'un".into(),
            art: Some("https://art".into()),
            uri: "x-sonosapi-stream:apres".into(),
            ..Item::default()
        };
        predict(&mut model, &Command::PlayItem("g".into(), item));
        assert!(model.waiting(&model.groups[0]));
        assert_eq!(
            pending_key(&Command::Next("g".into())).as_deref(),
            Some("track:g")
        );

        let mut shown = model.clone();
        shown.preview();
        let now = &shown.groups[0].now;
        assert_eq!(now.title, "Après");
        assert_eq!(now.subtitle, "Quelqu'un");
        assert_eq!(now.art.as_deref(), Some("https://art"));
        // What plays for real is untouched: history and favourites read it.
        assert_eq!(now.address, "x-file-cifs://avant");
        assert_eq!(model.groups[0].now.title, "Avant");
    }

    #[test]
    fn only_a_reading_after_the_player_took_the_order_confirms_it() {
        let asked = Instant::now();
        let mut pending = Pending {
            done: None,
            preview: None,
            before: "avant".into(),
        };
        let later = asked + Duration::from_millis(300);
        // Not accepted yet.
        assert!(!confirms(&pending, later, "après"));
        pending.done = Some(later);
        // Read before the player accepted: stale.
        assert!(!confirms(&pending, asked, "après"));
        // Read after, with another track: confirmed.
        assert!(confirms(
            &pending,
            later + Duration::from_millis(10),
            "après"
        ));
        // The same track again: only once the player had time to change.
        assert!(!confirms(
            &pending,
            later + Duration::from_millis(10),
            "avant"
        ));
        assert!(confirms(&pending, later + HOLD, "avant"));
    }

    fn room(uuid: &str, name: &str) -> Room {
        Room {
            uuid: uuid.into(),
            name: name.into(),
            ip: format!("10.0.0.{}", uuid.len()),
            speakers: 1,
            models: Vec::new(),
            volume: 30,
            mute: false,
            battery: None,
            sub: false,
            surrounds: false,
        }
    }

    /// Bureau leads Cuisine and plays "Avant"; Salon stands alone.
    fn house() -> Model {
        let mut model = one_group();
        model.groups[0].rooms.push(room("cuisine", "Cuisine"));
        model.groups.push(Group::alone(room("salon", "Salon")));
        model
    }

    fn rooms_of(model: &Model, id: &str) -> Vec<String> {
        model
            .group(id)
            .map(|g| g.rooms.iter().map(|r| r.name.clone()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn moving_a_coordinator_waits_for_the_players_to_name_its_successor() {
        let mut model = house();
        let join = Command::Join("g".into(), "salon".into());
        predict(&mut model, &join);
        assert!(model.moving("g"));
        assert_eq!(rooms_of(&model, "g"), ["Bureau", "Cuisine"]);
        assert_eq!(rooms_of(&model, "salon"), ["Salon"]);
        assert!(!behind(
            &topology(&[&["cuisine"], &["salon", "g"]]),
            &model.moves
        ));

        crate::demo::respond(&mut model, &join);
        assert_eq!(rooms_of(&model, "cuisine"), ["Cuisine"]);
        assert_eq!(rooms_of(&model, "salon"), ["Salon", "Bureau"]);
        assert!(model.group("g").is_none());
    }

    #[test]
    fn joining_a_room_does_not_repeat_a_demo_transfer() {
        let mut model = house();
        model.move_room("cuisine", None);
        let (commands, receiver) = channel();
        let engine = Engine {
            model: Arc::new(Mutex::new(model)),
            commands,
            ctx: egui::Context::default(),
        };
        engine.send(Command::Transfer("g".into(), "salon".into(), vec![]));
        engine.send(Command::Join("cuisine".into(), "salon".into()));
        for message in receiver.try_iter() {
            message.respond_in_demo(&engine.model);
        }
        let model = engine.snapshot();
        assert_eq!(model.group("salon").unwrap().now.title, "Avant");
        assert_eq!(rooms_of(&model, "salon"), ["Salon", "Cuisine"]);
    }

    #[test]
    fn a_transfer_to_another_coordinator_keeps_group_ids_unique() {
        let mut model = house();
        model.groups[1].now.title = "Musique".into();
        let transfer = Command::Transfer("salon".into(), "g".into(), vec![]);
        predict(&mut model, &transfer);
        assert_eq!(model.groups.len(), 2);
        assert_eq!(rooms_of(&model, "g"), ["Bureau", "Cuisine"]);
        assert_eq!(model.group("salon").unwrap().now.title, "Musique");

        crate::demo::respond(&mut model, &transfer);
        assert_eq!(rooms_of(&model, "g"), ["Bureau"]);
        assert_eq!(model.group("g").unwrap().now.title, "Musique");
        assert_eq!(rooms_of(&model, "cuisine"), ["Cuisine"]);
        assert_eq!(rooms_of(&model, "salon"), ["Salon"]);
    }

    #[test]
    fn a_transfer_shows_the_music_in_the_room_alone() {
        let mut model = house();
        predict(
            &mut model,
            &Command::Transfer("g".into(), "salon".into(), vec!["cuisine".into()]),
        );
        let salon = model.group("salon").unwrap();
        assert_eq!(salon.now.title, "Avant");
        assert_eq!(salon.volume, 30);
        assert_eq!(rooms_of(&model, "salon"), ["Salon"]);
        assert_eq!(rooms_of(&model, "g"), ["Bureau"]);
        assert_eq!(model.group("g").unwrap().now.title, "");
        assert_eq!(rooms_of(&model, "cuisine"), ["Cuisine"]);
        assert!(model.held("topology"));
    }

    fn names(model: &Model) -> Vec<String> {
        model
            .rooms_by_name()
            .iter()
            .map(|r| r.name.clone())
            .collect()
    }

    #[test]
    fn the_rooms_keep_their_order_when_one_joins_or_leaves() {
        let mut model = house();
        assert_eq!(names(&model), ["Bureau", "Cuisine", "Salon"]);
        predict(&mut model, &Command::Join("salon".into(), "g".into()));
        assert_eq!(rooms_of(&model, "g"), ["Bureau", "Cuisine", "Salon"]);
        assert_eq!(names(&model), ["Bureau", "Cuisine", "Salon"]);
        predict(&mut model, &Command::Leave("cuisine".into()));
        assert_eq!(rooms_of(&model, "cuisine"), ["Cuisine"]);
        assert_eq!(names(&model), ["Bureau", "Cuisine", "Salon"]);
    }

    /// A topology read: each group's room UUIDs, its coordinator first.
    fn topology(groups: &[&[&str]]) -> Vec<TopologyGroup> {
        groups
            .iter()
            .map(|uuids| TopologyGroup {
                members: uuids
                    .iter()
                    .map(|uuid| Member {
                        uuid: (*uuid).into(),
                        name: (*uuid).into(),
                        ip: String::new(),
                        invisible: false,
                        speakers: 1,
                        players: Vec::new(),
                        battery: None,
                        sub: false,
                        surrounds: false,
                    })
                    .collect(),
            })
            .collect()
    }

    #[test]
    fn a_known_room_can_reconnect_without_discovery() {
        let mut model = one_group();
        let mut other = room("salon", "Salon");
        other.ip = "10.0.0.5".into();
        model.groups.push(Group::alone(other));
        model.set_live(false);
        let model = Mutex::new(model);
        for seed in [None, Some("10.0.0.2")] {
            let (ip, groups) = find_topology(
                seed,
                &model,
                || panic!("a known room answered"),
                |ip| match ip {
                    "10.0.0.5" => Ok(topology(&[&["salon"]])),
                    _ => Err("Unreachable".into()),
                },
            )
            .unwrap();
            assert_eq!(ip, "10.0.0.5");
            assert_eq!(groups[0].members[0].uuid, "salon");
        }
    }

    #[test]
    fn discovery_finds_a_room_that_changed_address() {
        let (ip, _) = find_topology(
            Some("10.0.0.2"),
            &Mutex::new(one_group()),
            || Ok("10.0.0.9".into()),
            |ip| match ip {
                "10.0.0.9" => Ok(topology(&[&["g"]])),
                _ => Err("Unreachable".into()),
            },
        )
        .unwrap();
        assert_eq!(ip, "10.0.0.9");
    }

    #[test]
    fn missing_topology_only_stops_polling_before_the_first_room() {
        let mut model = Model::default();
        assert!(!model.can_poll_groups_after_failure("No reply".into()));
        assert_eq!(model.status, Status::Failed("No reply".into()));
        assert!(!model.live());

        let mut model = one_group();
        model.status = Status::Ready;
        assert!(model.can_poll_groups_after_failure("No reply".into()));
        assert_eq!(model.status, Status::Ready);
        assert!(model.accepts(&Command::Play("g".into())));
        model.set_live(false);
        assert!(model.can_poll_groups_after_failure("No reply".into()));
        assert!(!model.live());
    }

    #[test]
    fn no_reply_keeps_the_last_known_rooms_for_the_next_attempt() {
        let model = Mutex::new(one_group());
        let result = find_topology(
            None,
            &model,
            || Err("No SSDP reply".into()),
            |_| Err("Unreachable".into()),
        );
        assert_eq!(result.unwrap_err(), "No SSDP reply");
        assert_eq!(names(&model.lock().unwrap()), ["Bureau"]);
    }

    #[test]
    fn a_topology_read_before_the_players_regrouped_is_not_shown() {
        let mut model = house();
        predict(&mut model, &Command::Leave("cuisine".into()));
        predict(&mut model, &Command::Join("salon".into(), "g".into()));
        let before = topology(&[&["g", "cuisine"], &["salon"]]);
        assert!(behind(&before, &model.moves));
        let halfway = topology(&[&["g", "cuisine", "salon"]]);
        assert!(behind(&halfway, &model.moves));
        let after = topology(&[&["g", "salon"], &["cuisine"]]);
        assert!(!behind(&after, &model.moves));
    }

    #[test]
    fn a_room_that_never_moves_stops_holding_the_topology() {
        let mut model = house();
        predict(&mut model, &Command::Leave("cuisine".into()));
        model.moves.get_mut("cuisine").unwrap().1 = Instant::now() - PENDING_LIMIT;
        let before = topology(&[&["g", "cuisine"], &["salon"]]);
        assert!(!behind(&before, &model.moves));
        assert!(!model.moving("cuisine"));
    }

    #[test]
    fn a_moved_room_waits_for_the_players_and_the_others_do_not() {
        let mut model = house();
        predict(&mut model, &Command::Join("salon".into(), "g".into()));
        assert!(model.moving("salon"));
        assert!(!model.moving("cuisine"));
    }

    #[test]
    fn a_transfer_can_keep_one_room_of_the_group() {
        let mut model = house();
        predict(
            &mut model,
            &Command::Transfer("g".into(), "cuisine".into(), vec!["cuisine".into()]),
        );
        assert_eq!(model.group("cuisine").unwrap().now.title, "Avant");
        assert_eq!(rooms_of(&model, "g"), ["Bureau"]);
        assert_eq!(rooms_of(&model, "salon"), ["Salon"]);
        assert_eq!(model.groups.len(), 3);
    }

    #[test]
    fn a_song_read_while_loading_counts_once_it_plays() {
        let mut group = one_group().groups.remove(0);
        let song = |title: &str| NowPlaying {
            title: title.into(),
            subtitle: "System Of A Down".into(),
            source: Source::Queue,
            ..NowPlaying::default()
        };
        let mut last = None;
        let mut read = |group: &mut Group, playback, title: &str| {
            group.playback = playback;
            let now = song(title);
            let heard = listen(&mut last, group, &now, "u", "", 0);
            group.now = now;
            heard.into_iter().map(|e| e.title).collect::<Vec<_>>()
        };
        assert_eq!(
            read(&mut group, Playback::Playing, "Lonely Day"),
            ["Lonely Day"]
        );
        // Next: the player shows the new song before it plays it.
        assert!(read(&mut group, Playback::Loading, "Attack").is_empty());
        assert_eq!(read(&mut group, Playback::Playing, "Attack"), ["Attack"]);
        assert!(read(&mut group, Playback::Playing, "Attack").is_empty());
        // Paused and played again: still the same song.
        assert!(read(&mut group, Playback::Paused, "Attack").is_empty());
        assert!(read(&mut group, Playback::Playing, "Attack").is_empty());
    }

    #[test]
    fn a_loading_player_counts_as_playing() {
        let mut model = one_group();
        model.groups[0].playback = Playback::Loading;
        assert!(model.groups[0].playback.sounds());
        assert!(model.waiting(&model.groups[0]));
        assert!(!Playback::Paused.sounds());
    }

    #[test]
    fn a_favourite_shows_kept_before_the_players_list_it() {
        let mut model = one_group();
        let item = Item {
            title: "FIP".into(),
            uri: "x-sonosapi-stream:fip".into(),
            ..Item::default()
        };
        predict(&mut model, &Command::AddFavorite("g".into(), item));
        assert!(model.busy("fav"));
        assert_eq!(model.favorites.len(), 1);
        assert!(model.favorites[0].id.is_empty());

        let mut kept = model.favorites.to_vec();
        kept[0].id = "FV:2/12".into();
        model.favorites = Arc::new(kept);
        predict(
            &mut model,
            &Command::RemoveFavorite("g".into(), "FV:2/12".into()),
        );
        assert!(model.favorites.is_empty());
    }

    #[test]
    fn a_failed_queue_read_blocks_old_positions_until_the_next_read() {
        let mut model = one_group();
        let track = |title: &str| Item {
            title: title.into(),
            ..Item::default()
        };
        model.set_queue("g".into(), Ok(vec![track("A"), track("B"), track("C")]));
        let remove = Command::RemoveTrack("g".into(), 2);
        assert!(model.accepts(&remove));
        predict(&mut model, &remove);
        assert!(!model.accepts(&remove));
        // Still out when the display no longer shows it as pending.
        let accepted = Instant::now().checked_sub(Duration::from_secs(60));
        model.pending.get_mut("queue:g").unwrap().done = accepted;
        assert!(!model.busy("queue:g"));
        assert!(!model.accepts(&remove));
        model.set_queue("g".into(), Err("timeout".into()));
        model.pending.remove("queue:g");
        assert!(model.queue.1.is_empty());
        assert!(!model.accepts(&remove));
        assert!(!model.accepts(&Command::MoveTrack("g".into(), 2, 1)));
        assert!(!model.accepts(&Command::PlayTrack("g".into(), 2)));
        model.set_queue("g".into(), Ok(vec![track("A"), track("C")]));
        assert_eq!(model.queue.1[1].title, "C");
        assert!(model.accepts(&remove));
    }

    #[test]
    fn queue_edits_wait_on_the_group_they_touch() {
        let mut model = one_group();
        predict(&mut model, &Command::RemoveTrack("g".into(), 3));
        assert!(model.busy("queue:g"));
        assert!(!model.busy("queue:h"));
        assert_eq!(target(&Command::ClearQueue("g".into())), Some("g"));
        assert_eq!(pending_key(&Command::Volume("g".into(), 3)), None);
    }

    #[test]
    fn the_demo_takes_another_queue_edit_after_the_first() {
        let mut model = crate::demo::model();
        let edit = Command::MoveTrack(model.queue.0.clone(), 2, 1);
        predict(&mut model, &edit);
        assert!(!model.accepts(&edit));
        crate::demo::respond(&mut model, &edit);
        assert!(model.accepts(&edit));
    }

    #[test]
    fn the_demo_takes_another_favourite_after_the_first() {
        let mut model = crate::demo::model();
        let keep = Command::AddFavorite(model.queue.0.clone(), Item::default());
        predict(&mut model, &keep);
        assert!(model.busy("fav"));
        crate::demo::respond(&mut model, &keep);
        assert!(!model.busy("fav"));
    }

    #[test]
    fn a_moved_track_lands_before_the_one_it_was_dropped_on() {
        let moved = |track, before| {
            let mut list = vec!['a', 'b', 'c', 'd'];
            move_track(&mut list, track, before);
            list.into_iter().collect::<String>()
        };
        assert_eq!(moved(3, 1), "cabd");
        assert_eq!(moved(1, 3), "bacd");
        assert_eq!(moved(1, 5), "bcda");
        assert_eq!(moved(4, 2), "adbc");
        assert_eq!(moved(2, 2), "abcd");
        assert_eq!(moved(9, 1), "abcd");
    }

    #[test]
    fn a_fade_starts_lowers_and_gives_the_volume_back() {
        let fade = |last, dropped| Fade {
            from: 30,
            last,
            unconfirmed: None,
            rooms: Vec::new(),
            dropped,
        };
        // Not yet in the last minutes, or not playing: nothing.
        assert_eq!(fade_step(None, Some(600), true, 30, true), Step::Wait);
        assert_eq!(fade_step(None, Some(60), false, 30, true), Step::Wait);
        assert_eq!(fade_step(None, Some(60), true, 30, false), Step::Wait);
        assert_eq!(fade_step(None, Some(60), true, 30, true), Step::Start);
        // Halfway through the last two minutes: half the volume.
        assert_eq!(
            fade_step(Some(&fade(30, false)), Some(60), true, 30, true),
            Step::Lower(15)
        );
        assert_eq!(
            fade_step(Some(&fade(15, false)), Some(59), true, 15, true),
            Step::Wait
        );
        // Stopped by the timer, timer turned off, timer put back, or
        // fading turned off: the volumes come back.
        assert_eq!(
            fade_step(Some(&fade(1, false)), Some(0), false, 1, true),
            Step::Restore
        );
        assert_eq!(
            fade_step(Some(&fade(15, false)), None, true, 15, true),
            Step::Restore
        );
        assert_eq!(
            fade_step(Some(&fade(15, false)), Some(1800), true, 15, true),
            Step::Restore
        );
        assert_eq!(
            fade_step(Some(&fade(15, false)), Some(60), true, 15, false),
            Step::Restore
        );
        // Turned up by hand: the fade stops and gives nothing back.
        assert_eq!(
            fade_step(Some(&fade(15, false)), Some(50), true, 25, true),
            Step::Drop
        );
        assert_eq!(
            fade_step(Some(&fade(15, true)), Some(40), true, 25, true),
            Step::Wait
        );
        assert_eq!(
            fade_step(Some(&fade(15, true)), Some(0), false, 25, true),
            Step::Forget
        );
    }

    #[test]
    fn lowering_the_volume_by_hand_stops_the_fade() {
        let fade = Fade {
            from: 30,
            last: 15,
            unconfirmed: None,
            rooms: vec![("g".into(), 30), ("cuisine".into(), 20)],
            dropped: false,
        };
        assert_eq!(fade_step(Some(&fade), Some(56), true, 3, true), Step::Drop);
        assert_eq!(fade_step(Some(&fade), Some(56), true, 14, true), Step::Drop);
        let mut fades = HashMap::from([("g".into(), fade)]);
        stop_fade(&mut fades, &Mutex::new(house()), "cuisine");
        assert_eq!(
            fade_step(fades.get("g"), Some(4), true, 15, true),
            Step::Wait
        );
        assert_eq!(
            fade_step(fades.get("g"), None, false, 15, true),
            Step::Forget
        );
    }

    #[test]
    fn a_lost_volume_reply_does_not_cancel_the_fade() {
        let mut fade = Fade {
            from: 30,
            last: 15,
            unconfirmed: Some(14),
            rooms: vec![],
            dropped: false,
        };
        fade.observe(15);
        assert_eq!(
            fade_step(Some(&fade), Some(56), true, 15, true),
            Step::Lower(14)
        );
        assert_eq!(fade_step(Some(&fade), Some(56), true, 3, true), Step::Drop);
        fade.observe(14);
        assert_eq!(fade_step(Some(&fade), Some(56), true, 14, true), Step::Wait);
        assert_eq!(
            fade_step(Some(&fade), Some(52), true, 14, true),
            Step::Lower(13)
        );
        assert_eq!(fade_step(Some(&fade), None, false, 14, true), Step::Restore);
    }

    #[test]
    fn a_fade_follows_the_current_group_when_rooms_change() {
        let mut model = house();
        let fade = Fade {
            from: 30,
            last: 15,
            unconfirmed: None,
            rooms: vec![("g".into(), 30), ("cuisine".into(), 20)],
            dropped: false,
        };
        let mut fades = HashMap::from([("g".into(), fade)]);
        model.move_room("cuisine", None);
        model.move_room("salon", Some("g"));
        let model = Mutex::new(model);
        let restore: Vec<_> = fades["g"].volumes_to_restore(&model, "g").collect();
        assert_eq!(restore, [("g", "10.0.0.2".into(), 30)]);
        stop_fade(&mut fades, &model, "cuisine");
        assert!(!fades["g"].dropped);
        stop_fade(&mut fades, &model, "salon");
        assert!(fades["g"].dropped);
    }

    #[test]
    fn a_fade_goes_down_with_the_time_left() {
        assert_eq!(faded(30, 500), 30);
        assert_eq!(faded(30, FADE), 30);
        assert_eq!(faded(30, 60), 15);
        assert_eq!(faded(30, 1), 1);
        assert_eq!(faded(30, 0), 0);
    }

    /// Against a real room, stopped and with an empty queue. Nothing
    /// plays; the room is left with its empty queue loaded:
    /// `ONDES_LIVE_ROOM="Bureau" cargo test refused_album -- --ignored`.
    #[test]
    #[ignore = "needs speakers on the network"]
    fn a_refused_album_leaves_the_queue_of_a_real_room() {
        let name = std::env::var("ONDES_LIVE_ROOM").expect("ONDES_LIVE_ROOM");
        let client = Client::new();
        let seed = discover(Duration::from_secs(5)).unwrap();
        let topology = client.topology(&seed).unwrap();
        let mut rooms = topology.iter().flat_map(|g| &g.members);
        let room = rooms.find(|m| m.name == name).expect("the room exists");
        let ip = room.ip.clone();
        let queue = queue_uri(&room.uuid);
        let tracks = || client.browse(&ip, "Q:0", QUEUE_READ).unwrap();
        assert_eq!(client.transport_state(&ip).unwrap(), "STOPPED");
        assert!(tracks().is_empty(), "pick a room with an empty queue");

        let favorites = client.browse(&ip, "FV:2", 500).unwrap();
        let favorite = |scheme| favorites.iter().find(|f| f.uri.starts_with(scheme));
        let old = favorite("x-sonos-http:").expect("a track among the favourites");
        let album = favorite("x-rincon-cpcontainer:").expect("an album or a playlist");
        let gone = Item {
            uri: "x-rincon-cpcontainer:1006206cplaylist%3a0?sid=31".into(),
            ..album.clone()
        };

        for mode in ["NORMAL", "SHUFFLE"] {
            client.clear_queue(&ip).unwrap();
            client.set_uri(&ip, &queue, "").unwrap();
            for _ in 0..3 {
                client.enqueue(&ip, &old.uri, &old.metadata, None).unwrap();
            }
            client.set_play_mode(&ip, mode).unwrap();

            let refused = replace_queue(&client, &ip, &queue, &gone).unwrap_err();
            assert!(refusal(&refused).is_some(), "{refused}");
            assert_eq!(tracks().len(), 3);

            replace_queue(&client, &ip, &queue, album).unwrap();
            assert!(!tracks().is_empty());
            assert!(tracks().iter().all(|track| track.uri != old.uri));
            assert_eq!(client.play_mode(&ip).unwrap(), mode);
            println!("{mode}: {}", client.position(&ip).unwrap().title);
        }
        client.clear_queue(&ip).unwrap();
        client.set_play_mode(&ip, "NORMAL").unwrap();
    }

    #[test]
    fn an_error_names_the_room_and_not_its_address() {
        let model = one_group();
        let said = |error: &str| plain(&model, error.to_string());
        let refused = |action, code| {
            said(&format!(
                "{action} sur 10.0.0.2 : refusé par Sonos (code {code})"
            ))
        };
        assert_eq!(
            said("Play sur 10.0.0.2 : timeout: global"),
            "«\u{a0}Bureau\u{a0}» n'a pas répondu."
        );
        assert_eq!(
            said("Play on 10.0.0.2: timeout: global"),
            "«\u{a0}Bureau\u{a0}» n'a pas répondu."
        );
        assert_eq!(
            refused("Play", 701),
            "La lecture n'a pas démarré dans «\u{a0}Bureau\u{a0}»."
        );
        assert_eq!(
            refused("AddURIToQueue", 800),
            "Ajout refusé : ce contenu n'est peut-être plus disponible."
        );
        assert_eq!(
            refused("SetCrossfadeMode", 712),
            "Impossible avec ce qui joue dans «\u{a0}Bureau\u{a0}»."
        );
        assert_eq!(
            refused("SetVolume", 501),
            "Sonos a refusé cette action dans «\u{a0}Bureau\u{a0}»."
        );
        // Already written for people.
        let gone = "Cette pièce n'est plus sur le réseau.";
        assert_eq!(said(gone), gone);
    }

    #[test]
    fn only_the_end_of_the_queue_is_said_to_be_its_end() {
        let model = one_group();
        let next = |code| {
            plain(
                &model,
                format!("Next sur 10.0.0.2 : refusé par Sonos (code {code})"),
            )
        };
        assert_eq!(next(711), "Pas de titre suivant dans la file.");
        assert_eq!(
            next(701),
            "Impossible avec ce qui joue dans «\u{a0}Bureau\u{a0}»."
        );
    }

    #[test]
    fn a_refused_action_is_tried_once_more() {
        let refusal = || Err("Play sur 192.0.2.21 : refusé par Sonos (code 701)".to_string());
        assert_eq!(or_again(refusal(), || Ok(())), Ok(()));
        assert_eq!(or_again(refusal(), refusal), refusal());
    }

    /// What `start` sends for `uri` when the player refuses the first
    /// `Play` with `code`.
    fn sent_after_refusal(uri: &str, code: u32) -> Vec<String> {
        let sent = std::cell::RefCell::new(Vec::new());
        let started = start(uri, |action| {
            sent.borrow_mut().push(action.to_string());
            if sent.borrow().len() == 1 {
                return Err(format!("Play sur 192.0.2.21 : refusé (code {code})"));
            }
            Ok(())
        });
        assert_eq!(started, Ok(()));
        sent.into_inner()
    }

    #[test]
    fn a_stuck_radio_is_stopped_before_the_second_try() {
        let radio = "x-sonosapi-stream:station%3aFIP?sid=585";
        assert_eq!(sent_after_refusal(radio, 701), ["Play", "Stop", "Play"]);
        assert_eq!(sent_after_refusal(radio, 800), ["Play", "Play"]);
    }

    #[test]
    fn a_queue_keeps_its_place_when_play_is_tried_again() {
        let queue = queue_uri("RINCON_A");
        assert_eq!(sent_after_refusal(&queue, 701), ["Play", "Play"]);
    }

    #[test]
    fn an_action_without_an_answer_is_not_sent_twice() {
        let silence = || Err("Play sur 192.0.2.21 : timeout: global".to_string());
        assert_eq!(or_again(silence(), || panic!("sent twice")), silence());
        assert_eq!(or_again(Ok(()), || panic!("sent twice")), Ok(()));
    }

    #[test]
    fn play_modes_round_trip() {
        for shuffle in [false, true] {
            for repeat in [Repeat::Off, Repeat::All, Repeat::One] {
                assert_eq!(
                    parse_play_mode(play_mode(shuffle, repeat)),
                    (shuffle, repeat)
                );
            }
        }
    }

    #[test]
    fn coalesce_keeps_the_last_volume_per_room() {
        let batch = vec![
            Command::Volume("a".into(), 10),
            Command::Volume("b".into(), 20),
            Command::Volume("a".into(), 12),
            Command::Next("g".into()),
        ];
        let kept = coalesce(batch);
        assert_eq!(kept.len(), 3);
        assert_eq!(
            coalesce(vec![
                Command::LoadAudio("a".into()),
                Command::LoadAudio("a".into()),
            ])
            .len(),
            1
        );
        assert!(matches!(&kept[1], Command::Volume(uuid, 12) if uuid == "a"));
    }

    #[test]
    fn media_is_read_again_only_when_the_track_changes() {
        assert!(track_changed(None, Some("a")));
        assert!(track_changed(Some("a"), None));
        assert!(track_changed(Some("b"), Some("a")));
        assert!(!track_changed(Some("a"), Some("a")));
    }

    #[test]
    fn radio_shows_the_station_not_the_file() {
        let position = crate::sonos::Position {
            uri: "aac://https://icecast.radiofrance.fr/fip-hifi.aac".into(),
            title: "fip-hifi.aac".into(),
            stream_content: "fip-hifi.aac".into(),
            ..Default::default()
        };
        let media = Media {
            uri: "x-sonosapi-stream:station%3aFIP?sid=585".into(),
            title: "FIP".into(),
            art: Some("https://www.radiofrance.fr/fip.jpg".into()),
        };
        let now = now_playing(&position, &media, "10.0.0.1");
        assert_eq!(now.source, Source::Radio);
        assert_eq!(now.title, "FIP");
        assert!(now.subtitle.is_empty());
        // The bare stream has no logo; the station's stands in for it.
        assert_eq!(
            now.art.as_deref(),
            Some("https://www.radiofrance.fr/fip.jpg")
        );
        // The player's own word while it connects is no song.
        let buffering = crate::sonos::Position {
            stream_content: "ZPSTR_BUFFERING".into(),
            ..position
        };
        assert!(
            now_playing(&buffering, &media, "10.0.0.1")
                .subtitle
                .is_empty()
        );
    }

    #[test]
    fn services_come_from_the_track_address() {
        assert_eq!(
            service("x-sonos-http:track.flac?sid=31&flags=1"),
            Some("Qobuz")
        );
        assert_eq!(service("x-file-cifs://nas/song.mp3"), None);
    }
}
