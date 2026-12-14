//! The music services' side: which ones the house uses, signing in to
//! them, and the searches and folders the Explore view shows. It runs on
//! threads of its own, so a slow service never holds up the players.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::i18n::{Lang, l, lang};
use crate::smapi::{
    Auth, Caller, Entry, Failure, Kind, Link, Page, Service, Token, parse_services,
};
use crate::sonos::Client;

/// Whether Ondes can search a service.
#[derive(Clone, Debug, PartialEq)]
pub enum Access {
    /// No account needed.
    Open,
    /// Signed in from Ondes.
    Ready,
    /// Needs its owner to sign in once.
    SignIn,
    /// The sign-in page is open in the browser.
    Waiting(String),
    Failed(String),
}

impl Access {
    pub fn usable(&self) -> bool {
        matches!(self, Access::Open | Access::Ready)
    }
}

/// A service as the Explore view lists it.
#[derive(Clone, Debug)]
pub struct Source {
    pub id: u32,
    pub name: String,
    pub access: Access,
    /// What it can search for.
    pub kinds: Vec<Kind>,
    /// Added by hand, not found in the favourites.
    pub added: bool,
}

/// One service's answer to one category of a search.
#[derive(Clone, Debug)]
pub struct Batch {
    pub service: u32,
    pub kind: Kind,
    pub entries: Vec<Entry>,
    pub millis: u32,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Search {
    pub term: String,
    pub scope: Option<u32>,
    pub kind: Option<Kind>,
    pub batches: Vec<Arc<Batch>>,
    /// Requests still out.
    pub pending: usize,
}

/// A folder of a service, as the Explore view opened it.
#[derive(Clone, Debug)]
pub struct Folder {
    pub page: Option<Page>,
    pub error: Option<String>,
    /// When it was last asked for, to forget the oldest first.
    used: u64,
}

/// A folder's place: its service and its id.
pub type Place = (u32, String);

/// How many folders are kept, so going back shows them at once.
const KEPT_FOLDERS: usize = 48;

/// The id under which a track's own entry is kept.
pub fn track_place(service: u32, id: &str) -> Place {
    (service, format!("ondes:piste:{id}"))
}

/// The id under which an artist's tracks, searched by name, are kept.
pub fn artist_tracks_id(name: &str) -> String {
    format!("ondes:titres:{name}")
}

#[derive(Clone, Debug, Default)]
pub struct Shelf {
    /// Set once the players have named their services.
    pub ready: bool,
    pub error: Option<String>,
    pub services: Vec<Source>,
    /// Every service the players offer, by name, to add one by hand.
    pub offered: Vec<(u32, String)>,
    pub search: Arc<Search>,
    pub folders: HashMap<Place, Arc<Folder>>,
    /// Replies from before a sign-out belong to the previous account.
    sessions: HashMap<u32, u64>,
    /// What tracks and streams are made of, by their address; none when
    /// it could not be read.
    pub qualities: HashMap<String, Option<crate::quality::Quality>>,
}

impl Shelf {
    pub fn service(&self, id: u32) -> Option<&Source> {
        self.services.iter().find(|s| s.id == id)
    }

    pub fn session(&self, id: u32) -> u64 {
        self.sessions.get(&id).copied().unwrap_or_default()
    }

    fn finish_folder(&mut self, place: Place, session: u64, answer: Result<Page, String>) {
        if self.session(place.0) != session {
            return;
        }
        if let Some(folder) = self.folders.get_mut(&place) {
            let folder = Arc::make_mut(folder);
            match answer {
                Ok(page) => folder.page = Some(page),
                Err(error) => folder.error = Some(error),
            }
        }
    }

    fn finish_batch(&mut self, session: u64, batch: Arc<Batch>) {
        let current = self.session(batch.service) == session;
        let search = Arc::make_mut(&mut self.search);
        search.pending = search.pending.saturating_sub(1);
        if current {
            search.batches.push(batch);
        }
    }
}

/// Where to read what a track is made of.
pub enum Probe {
    /// A radio's own stream.
    Stream(String),
    /// A service's track, whose file the service gives.
    Track(u32, String),
}

pub enum Ask {
    /// What the track or stream at `key` is made of.
    Quality {
        key: String,
        probe: Probe,
    },
    /// A player to ask, and the services the house's favourites and
    /// history use.
    Setup {
        ip: String,
        services: Vec<u32>,
    },
    Search {
        term: String,
        scope: Option<u32>,
        kind: Option<Kind>,
    },
    /// A folder, again if it failed before.
    Browse {
        service: u32,
        id: String,
    },
    /// An artist's tracks, from a search of their name in one service,
    /// for services whose artists hold only albums.
    ArtistTracks {
        service: u32,
        name: String,
    },
    /// A track's entry, for its artist and album.
    Track {
        service: u32,
        id: String,
    },
    SignIn(u32),
    SignOut(u32),
    /// A service the favourites do not use, listed from now on.
    Add(u32),
    Remove(u32),
}

pub struct Library {
    pub state: Arc<Mutex<Shelf>>,
    asks: Sender<Ask>,
}

impl Library {
    pub fn start(ctx: egui::Context) -> Self {
        let (asks, receiver) = channel();
        let shared = Shared::new(ctx, Tokens::open(), Added::open());
        let state = Arc::clone(&shared.state);
        std::thread::Builder::new()
            .name("services".into())
            .spawn(move || run(Arc::new(shared), receiver))
            .expect("the services thread starts");
        Self { state, asks }
    }

    /// A library that reaches no service, for the demo: what it is asked
    /// goes nowhere.
    pub fn idle() -> Self {
        let (asks, _) = channel();
        Self {
            state: Arc::default(),
            asks,
        }
    }

    pub fn ask(&self, ask: Ask) {
        let _ = self.asks.send(ask);
    }

    pub fn snapshot(&self) -> Shelf {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

/// A service and the searches its presentation map lists.
#[derive(Clone)]
struct Known {
    service: Service,
    categories: Vec<(Kind, String)>,
}

struct Shared {
    state: Arc<Mutex<Shelf>>,
    ctx: egui::Context,
    caller: Mutex<Option<Caller>>,
    services: Mutex<HashMap<u32, Known>>,
    tokens: Mutex<Tokens>,
    added: Mutex<Added>,
    /// The latest search: answers to older ones are dropped.
    generation: AtomicU64,
}

impl Shared {
    fn new(ctx: egui::Context, tokens: Tokens, added: Added) -> Self {
        Self {
            state: Arc::default(),
            ctx,
            caller: Mutex::new(None),
            services: Mutex::default(),
            tokens: Mutex::new(tokens),
            added: Mutex::new(added),
            generation: AtomicU64::new(0),
        }
    }

    fn edit(&self, edit: impl FnOnce(&mut Shelf)) {
        if let Ok(mut state) = self.state.lock() {
            edit(&mut state);
        }
        self.ctx.request_repaint();
    }

    fn caller(&self) -> Option<Caller> {
        self.caller.lock().ok()?.clone()
    }

    fn known(&self, id: u32) -> Option<Known> {
        self.services.lock().ok()?.get(&id).cloned()
    }

    fn set_access(&self, id: u32, access: Access) {
        self.edit(|shelf| {
            if access == Access::SignIn {
                *shelf.sessions.entry(id).or_default() += 1;
                shelf.folders.retain(|(service, _), _| *service != id);
                Arc::make_mut(&mut shelf.search)
                    .batches
                    .retain(|batch| batch.service != id);
            }
            if let Some(source) = shelf.services.iter_mut().find(|s| s.id == id) {
                source.access = access;
            }
        });
    }

    fn sign_out(&self, id: u32) {
        if let Ok(mut tokens) = self.tokens.lock() {
            tokens.remove(id);
            self.set_access(id, Access::SignIn);
        }
    }

    /// Check the attempt and apply the reply under the same lock as cancellation.
    fn update_link(
        &self,
        id: u32,
        attempt: u64,
        update: impl FnOnce(&mut Tokens) -> Access,
    ) -> bool {
        let Ok(mut tokens) = self.tokens.lock() else {
            return false;
        };
        if !tokens.current(id, attempt) {
            return false;
        }
        self.set_access(id, update(&mut tokens));
        true
    }

    /// A concurrent call may have replaced or removed the token in the meantime.
    fn with_token<T>(
        &self,
        id: u32,
        call: impl FnOnce(&mut Option<Token>) -> Result<T, Failure>,
    ) -> Result<T, String> {
        let before = self.tokens.lock().ok().and_then(|t| t.get(id));
        let mut token = before.clone();
        let result = call(&mut token);
        let refused = matches!(result, Err(Failure::SignedOut));
        if before.is_some()
            && (refused || token != before)
            && let Ok(mut tokens) = self.tokens.lock()
            && tokens.get(id) == before
        {
            if refused {
                tokens.remove(id);
                self.set_access(id, Access::SignIn);
            } else if let Some(token) = token {
                tokens.set(id, token);
            }
        }
        result.map_err(String::from)
    }
}

fn run(shared: Arc<Shared>, asks: Receiver<Ask>) {
    let mut wanted: Vec<u32> = Vec::new();
    let mut player = String::new();
    while let Ok(ask) = asks.recv() {
        match ask {
            Ask::Setup { ip, services } => {
                if services == wanted && shared.caller().is_some() {
                    continue;
                }
                wanted = services;
                player = ip.clone();
                if let Err(error) = setup(&shared, &ip, &wanted) {
                    log::warn!("services : {error}");
                    // So the same list, asked again, tries again.
                    wanted.clear();
                    shared.edit(|s| s.error = Some(error));
                }
            }
            Ask::Search { term, scope, kind } => search(&shared, term, scope, kind),
            Ask::Browse { service, id } => browse(&shared, service, id),
            Ask::ArtistTracks { service, name } => artist_tracks(&shared, service, name),
            Ask::Track { service, id } => fetch_folder(
                &shared,
                track_place(service, &id),
                move |caller, known, token| caller.media(&known.service, token, &id),
            ),
            Ask::Quality { key, probe } => {
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || {
                    let url = match probe {
                        Probe::Stream(url) => Some(url),
                        Probe::Track(id, item) => {
                            let (Some(caller), Some(known)) = (shared.caller(), shared.known(id))
                            else {
                                // Services not read yet: asked again later.
                                return;
                            };
                            shared
                                .with_token(id, |token| {
                                    caller.media_uri(&known.service, token, &item)
                                })
                                .ok()
                        }
                    };
                    let quality = url.and_then(|url| crate::quality::probe(&url));
                    shared.edit(|shelf| {
                        shelf.qualities.insert(key, quality);
                    });
                });
            }
            Ask::SignIn(id) => {
                let Ok(mut tokens) = shared.tokens.lock() else {
                    continue;
                };
                let attempt = tokens.next_attempt(id);
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || sign_in(&shared, id, attempt));
            }
            Ask::SignOut(id) => shared.sign_out(id),
            Ask::Add(id) | Ask::Remove(id) => {
                if let Ok(mut added) = shared.added.lock() {
                    added.set(id, matches!(ask, Ask::Add(_)));
                }
                if let Ask::Remove(id) = ask {
                    shared.sign_out(id);
                }
                if let Err(error) = setup(&shared, &player, &wanted) {
                    shared.edit(|s| s.error = Some(error));
                }
            }
        }
    }
}

/// Reads the household and the players' services, then the searches of
/// the ones the house uses.
fn setup(shared: &Shared, ip: &str, wanted: &[u32]) -> Result<(), String> {
    if shared.caller().is_none() {
        let client = Client::new();
        let household = client.household(ip)?;
        // Without it, services answer with obscure errors; say why.
        let device = client.serial(ip).map_err(|e| match lang() {
            Lang::Fr => format!("numéro de série introuvable : {e}"),
            Lang::En => format!("Serial number not found: {e}"),
        })?;
        let services = parse_services(&client.music_services(ip)?);
        if let Ok(mut caller) = shared.caller.lock() {
            *caller = Some(Caller::new(household, device));
        }
        if let Ok(mut known) = shared.services.lock() {
            for service in services {
                known.insert(
                    service.id,
                    Known {
                        service,
                        categories: Vec::new(),
                    },
                );
            }
        }
    }
    let caller = shared
        .caller()
        .ok_or(l("pas de foyer Sonos", "No Sonos household"))?;
    let signed_in: Vec<u32> = shared.tokens.lock().map(|t| t.ids()).unwrap_or_default();
    let added: Vec<u32> = shared
        .added
        .lock()
        .map(|a| a.ids.clone())
        .unwrap_or_default();
    let mut ids: Vec<u32> = wanted
        .iter()
        .chain(&signed_in)
        .chain(&added)
        .copied()
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let services: Vec<Known> = ids
        .iter()
        .filter_map(|id| shared.known(*id))
        .filter(|k| k.service.auth != Auth::Other)
        .collect();
    // Each service's presentation map, fetched side by side.
    let read: Vec<Known> = std::thread::scope(|scope| {
        let handles: Vec<_> = services
            .into_iter()
            .map(|mut known| {
                let caller = &caller;
                scope.spawn(move || {
                    if known.categories.is_empty()
                        && let Some(manifest) = &known.service.manifest
                    {
                        match caller.search_categories(manifest) {
                            Ok(categories) => known.categories = categories,
                            Err(error) => log::warn!("{} : {error}", known.service.name),
                        }
                    }
                    known
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    if let Ok(mut known) = shared.services.lock() {
        for k in &read {
            known.insert(k.service.id, k.clone());
        }
    }
    let mut sources: Vec<Source> = read
        .iter()
        .map(|k| {
            let access = if k.service.auth == Auth::Anonymous {
                Access::Open
            } else if signed_in.contains(&k.service.id) {
                Access::Ready
            } else {
                Access::SignIn
            };
            Source {
                id: k.service.id,
                name: display_name(&k.service.name),
                access,
                kinds: k.categories.iter().map(|(kind, _)| *kind).collect(),
                added: added.contains(&k.service.id) && !wanted.contains(&k.service.id),
            }
        })
        .collect();
    let mut offered: Vec<(u32, String)> = shared
        .services
        .lock()
        .map(|known| {
            known
                .values()
                .filter(|k| k.service.auth != Auth::Other && !ids.contains(&k.service.id))
                .map(|k| (k.service.id, display_name(&k.service.name)))
                .collect()
        })
        .unwrap_or_default();
    offered.sort_by_key(|(_, name)| name.to_lowercase());
    shared.edit(|shelf| {
        // A sign-in or renewal may have finished while the manifests loaded.
        for source in &mut sources {
            if let Some(previous) = shelf.service(source.id) {
                source.access = previous.access.clone();
            }
        }
        sources.sort_by_key(|s| (!s.access.usable(), s.name.to_lowercase()));
        shelf.services = sources;
        shelf.offered = offered;
        shelf.ready = true;
        shelf.error = None;
    });
    Ok(())
}

/// Asks every service in scope, one thread per service and category,
/// and shows each answer as it comes.
fn search(shared: &Arc<Shared>, term: String, scope: Option<u32>, kind: Option<Kind>) {
    let generation = shared.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let term = term.trim().to_string();
    let usable: Vec<_> = shared
        .state
        .lock()
        .map(|shelf| {
            shelf
                .services
                .iter()
                .filter(|s| s.access.usable() && scope.is_none_or(|id| id == s.id))
                .map(|s| (s.id, shelf.session(s.id)))
                .collect()
        })
        .unwrap_or_default();
    let caller = shared.caller();
    let mut requests = Vec::new();
    if !term.is_empty() && caller.is_some() {
        for (id, session) in usable {
            let Some(known) = shared.known(id) else {
                continue;
            };
            for (category, mapped) in &known.categories {
                if kind.is_none_or(|k| k == *category) {
                    requests.push((known.clone(), session, *category, mapped.clone()));
                }
            }
        }
    }
    let pending = requests.len();
    shared.edit(|shelf| {
        shelf.search = Arc::new(Search {
            term: term.clone(),
            scope,
            kind,
            batches: Vec::new(),
            pending,
        });
    });
    let Some(caller) = caller else {
        return;
    };
    // A wide search shows a few of each; a narrow one shows more.
    let count = if kind.is_some() { 40 } else { 8 };
    for (known, session, category, mapped) in requests {
        let shared = Arc::clone(shared);
        let caller = caller.clone();
        let term = term.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            let answer = shared.with_token(known.service.id, |token| {
                caller.search(&known.service, token, &mapped, &term, count)
            });
            let millis = started.elapsed().as_millis() as u32;
            let (entries, error) = match answer {
                Ok(page) => (page.entries, None),
                Err(error) => (Vec::new(), Some(error)),
            };
            let batch = Arc::new(Batch {
                service: known.service.id,
                kind: category,
                entries,
                millis,
                error,
            });
            shared.edit(|shelf| {
                // Checked under the lock, where a newer search would
                // already have replaced this one.
                if shared.generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                shelf.finish_batch(session, batch);
            });
        });
    }
}

fn browse(shared: &Arc<Shared>, service: u32, id: String) {
    fetch_folder(
        shared,
        (service, id.clone()),
        move |caller, known, token| caller.browse(&known.service, token, &id, 100),
    );
}

/// Searches the artist's name for tracks and keeps the ones by them,
/// in the order the service ranks them.
fn artist_tracks(shared: &Arc<Shared>, service: u32, name: String) {
    let place = (service, artist_tracks_id(&name));
    fetch_folder(shared, place, move |caller, known, token| {
        let category = known
            .categories
            .iter()
            .find(|(kind, _)| *kind == Kind::Track)
            .map(|(_, mapped)| mapped.clone())
            .ok_or_else(|| {
                Failure::Other(l("Pas de recherche de titres", "No track search").into())
            })?;
        let mut page = caller.search(&known.service, token, &category, &name, 40)?;
        let wanted = crate::widgets::fold(&name);
        page.entries
            .retain(|e| crate::widgets::fold(&e.subtitle).contains(&wanted));
        page.entries.truncate(10);
        page.total = page.entries.len() as u32;
        Ok(page)
    });
}

/// Loads a folder unless it is kept already, then keeps it.
fn fetch_folder(
    shared: &Arc<Shared>,
    place: Place,
    load: impl FnOnce(&Caller, &Known, &mut Option<Token>) -> std::result::Result<Page, Failure>
    + Send
    + 'static,
) {
    let mut session = None;
    shared.edit(|shelf| {
        if !shelf.service(place.0).is_some_and(|s| s.access.usable()) {
            return;
        }
        let used = shelf.folders.values().map(|f| f.used).max().unwrap_or(0) + 1;
        if let Some(kept) = shelf.folders.get_mut(&place)
            && kept.error.is_none()
        {
            Arc::make_mut(kept).used = used;
            return;
        }
        session = Some(shelf.session(place.0));
        if shelf.folders.len() >= KEPT_FOLDERS
            && let Some(oldest) = shelf
                .folders
                .iter()
                .min_by_key(|(_, f)| f.used)
                .map(|(k, _)| k.clone())
        {
            shelf.folders.remove(&oldest);
        }
        shelf.folders.insert(
            place.clone(),
            Arc::new(Folder {
                page: None,
                error: None,
                used,
            }),
        );
    });
    let Some(session) = session else { return };
    let (Some(caller), Some(known)) = (shared.caller(), shared.known(place.0)) else {
        let error = l("Services pas encore lus", "Services not read yet");
        shared.edit(|s| s.finish_folder(place, session, Err(error.into())));
        return;
    };
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        let answer = shared.with_token(known.service.id, |token| load(&caller, &known, token));
        shared.edit(|s| s.finish_folder(place, session, answer));
    });
}

/// Opens the service's sign-in page in the browser, then asks every few
/// seconds for ten minutes whether its owner signed in.
fn sign_in(shared: &Shared, id: u32, attempt: u64) {
    let (Some(caller), Some(known)) = (shared.caller(), shared.known(id)) else {
        return;
    };
    let link: Link = match caller.begin_link(&known.service) {
        Ok(link) => link,
        Err(error) => {
            shared.update_link(id, attempt, |_| Access::Failed(error));
            return;
        }
    };
    if !shared.update_link(id, attempt, |_| Access::Waiting(link.url.clone())) {
        return;
    }
    open_in_browser(&link.url);
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(600) {
        std::thread::sleep(Duration::from_secs(3));
        if !shared.tokens.lock().is_ok_and(|t| t.current(id, attempt)) {
            return;
        }
        match caller.finish_link(&known.service, &link) {
            Ok(token) => {
                shared.update_link(id, attempt, |tokens| {
                    tokens.set(id, token);
                    Access::Ready
                });
                return;
            }
            Err(Failure::NotLinkedYet) => {}
            Err(failure) => {
                shared.update_link(id, attempt, |_| Access::Failed(failure.into()));
                return;
            }
        }
    }
    shared.update_link(id, attempt, |_| Access::SignIn);
}

pub fn open_in_browser(url: &str) {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(error) = std::process::Command::new(opener).arg(url).spawn() {
        log::warn!("navigateur : {error}");
    }
}

/// A file in the app's folder, where eframe keeps its own:
/// `~/Library/Application Support/Ondes` on the Mac,
/// `~/.local/share/ondes` on Linux.
pub fn data_file(name: &str) -> Option<PathBuf> {
    Some(eframe::storage_dir("Ondes")?.join(name))
}

/// A service's name without the "(New)" Sonos gives some.
fn display_name(name: &str) -> String {
    name.replace(" (New)", "")
}

/// The services added by hand, one id a line, kept between launches.
struct Added {
    path: Option<PathBuf>,
    ids: Vec<u32>,
}

impl Added {
    fn open() -> Self {
        let path = data_file("services.txt");
        let ids = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|text| text.lines().filter_map(|l| l.trim().parse().ok()).collect())
            .unwrap_or_default();
        Self { path, ids }
    }

    fn set(&mut self, id: u32, on: bool) {
        self.ids.retain(|i| *i != id);
        if on {
            self.ids.push(id);
        }
        let Some(path) = &self.path else {
            return;
        };
        let text: String = self.ids.iter().map(|id| format!("{id}\n")).collect();
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(path, text));
        if let Err(error) = written {
            log::warn!("services ajoutés : {error}");
        }
    }
}

/// The tokens services gave Ondes, kept in a file only its owner reads.
struct Tokens {
    path: Option<PathBuf>,
    tokens: HashMap<u32, Token>,
    attempts: HashMap<u32, u64>,
}

impl Tokens {
    fn open() -> Self {
        let path = data_file("comptes.tsv");
        let tokens = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|text| {
                text.lines()
                    .filter_map(|line| {
                        let mut fields = line.split('\t');
                        let id = fields.next()?.parse().ok()?;
                        let token = fields.next()?.to_string();
                        let key = fields.next()?.to_string();
                        Some((id, Token { token, key }))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            path,
            tokens,
            attempts: HashMap::new(),
        }
    }

    fn next_attempt(&mut self, id: u32) -> u64 {
        let attempt = self.attempts.entry(id).or_default();
        *attempt += 1;
        *attempt
    }

    fn current(&self, id: u32, attempt: u64) -> bool {
        self.attempts.get(&id) == Some(&attempt)
    }

    fn get(&self, id: u32) -> Option<Token> {
        self.tokens.get(&id).cloned()
    }

    fn ids(&self) -> Vec<u32> {
        self.tokens.keys().copied().collect()
    }

    fn set(&mut self, id: u32, token: Token) {
        self.tokens.insert(id, token);
        self.save();
    }

    fn remove(&mut self, id: u32) {
        self.next_attempt(id);
        if self.tokens.remove(&id).is_some() {
            self.save();
        }
    }

    fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        let text: String = self
            .tokens
            .iter()
            .map(|(id, t)| format!("{id}\t{}\t{}\n", t.token, t.key))
            .collect();
        // Readable by its owner only from the start, and swapped in whole,
        // so a crash never leaves half the tokens.
        let fresh = path.with_extension("tsv.tmp");
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                use std::io::Write;
                use std::os::unix::fs::OpenOptionsExt;
                std::fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .mode(0o600)
                    .open(&fresh)?
                    .write_all(text.as_bytes())
            })
            .and_then(|()| std::fs::rename(&fresh, path));
        if let Err(error) = written {
            log::warn!("comptes : {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(value: &str) -> Token {
        Token {
            token: value.into(),
            key: String::new(),
        }
    }

    fn service() -> Shared {
        let tokens = Tokens {
            path: None,
            attempts: HashMap::new(),
            tokens: HashMap::from([(1, token("first"))]),
        };
        let added = Added {
            path: None,
            ids: vec![],
        };
        let shared = Shared::new(egui::Context::default(), tokens, added);
        shared.edit(|s| {
            s.services.push(Source {
                id: 1,
                name: "Music".into(),
                access: Access::Ready,
                kinds: vec![],
                added: false,
            })
        });
        shared
    }

    fn playlists(service: u32) -> Arc<Batch> {
        Arc::new(Batch {
            service,
            kind: Kind::Playlist,
            entries: vec![Entry::default()],
            millis: 1,
            error: None,
        })
    }

    fn folder(page: Option<Page>) -> Arc<Folder> {
        Arc::new(Folder {
            page,
            error: None,
            used: 1,
        })
    }

    #[test]
    fn signing_out_keeps_the_other_services_folders_and_results() {
        let shared = service();
        shared.edit(|s| {
            for id in [1, 2] {
                s.folders
                    .insert((id, "root".into()), folder(Some(Page::default())));
                s.finish_batch(s.session(id), playlists(id));
            }
        });
        shared.sign_out(1);
        let s = shared.state.lock().unwrap();
        assert!(!s.folders.contains_key(&(1, "root".into())));
        assert!(s.folders.contains_key(&(2, "root".into())));
        assert_eq!(s.search.batches.len(), 1);
        assert_eq!(s.search.batches[0].service, 2);
    }

    #[test]
    fn late_pages_and_search_results_cannot_reach_the_next_account() {
        let shared = service();
        let place = (1, "root".to_string());
        let old = shared.state.lock().unwrap().session(1);
        let _ = shared.with_token(1, |_| Err::<(), _>(Failure::SignedOut));
        let attempt = shared.tokens.lock().unwrap().next_attempt(1);
        assert!(shared.update_link(1, attempt, |tokens| {
            tokens.set(1, token("second"));
            Access::Ready
        }));
        let mut s = shared.state.lock().unwrap();
        s.folders.insert(place.clone(), folder(None));
        Arc::make_mut(&mut s.search).pending = 1;
        s.finish_folder(place.clone(), old, Ok(Page::default()));
        s.finish_batch(old, playlists(1));
        assert!(s.folders[&place].page.is_none());
        assert!(s.search.batches.is_empty());
        assert_eq!(s.search.pending, 0);
        let current = s.session(1);
        s.finish_folder(place.clone(), current, Ok(Page::default()));
        assert!(s.folders[&place].page.is_some());
    }

    #[test]
    fn a_late_refresh_cannot_restore_a_revoked_token() {
        let shared = service();
        shared
            .with_token(1, |pending| {
                shared.sign_out(1);
                *pending = Some(token("renewed"));
                Ok(())
            })
            .unwrap();
        assert!(shared.tokens.lock().unwrap().get(1).is_none());
    }

    #[test]
    fn a_late_refusal_cannot_remove_a_renewed_token() {
        let shared = service();
        let result = shared.with_token(1, |_| {
            shared
                .with_token(1, |pending| {
                    *pending = Some(token("renewed"));
                    Ok(())
                })
                .unwrap();
            Err::<(), _>(Failure::SignedOut)
        });
        assert!(result.is_err());
        assert!(shared.tokens.lock().unwrap().get(1) == Some(token("renewed")));
        assert_eq!(
            shared.state.lock().unwrap().service(1).unwrap().access,
            Access::Ready
        );
    }

    #[test]
    fn canceling_a_link_discards_its_reply_even_after_another_attempt() {
        let shared = service();
        shared.sign_out(1);
        let first = shared.tokens.lock().unwrap().next_attempt(1);
        assert!(shared.update_link(1, first, |_| Access::Waiting(String::new())));
        shared.sign_out(1);
        assert!(!shared.update_link(1, first, |_| Access::Ready));
        let second = shared.tokens.lock().unwrap().next_attempt(1);
        shared.update_link(1, first, |tokens| {
            tokens.set(1, token("obsolete"));
            Access::Ready
        });
        assert!(shared.tokens.lock().unwrap().get(1).is_none());
        assert_eq!(
            shared.state.lock().unwrap().service(1).unwrap().access,
            Access::SignIn
        );
        shared.update_link(1, second, |tokens| {
            tokens.set(1, token("current"));
            Access::Ready
        });
        assert!(shared.tokens.lock().unwrap().get(1) == Some(token("current")));
    }
}
