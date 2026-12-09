//! The services' logos: the icon of their app on the App Store, fetched
//! once and kept in `~/Library/Application Support/Ondes/logos`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{Rect, Ui};
use fastframe_ui::tokens;

use crate::icons::Icon;

/// Each Sonos service's app, by its App Store id. Checked one by one:
/// the app's name and seller match the service's (a search on the name
/// alone found a bank for Neon and a remote control for Harmony).
const APPS: &[(u32, u64)] = &[
    (2, 292738169),     // Deezer
    (9, 324684580),     // Spotify
    (31, 946429340),    // Qobuz
    (36, 391429572),    // HEARTS of SPACE
    (44, 414315986),    // Hype Machine
    (45, 714281345),    // DMD2 Music
    (144, 918425515),   // Calm Radio
    (157, 706408639),   // Bandcamp
    (160, 336353151),   // SoundCloud
    (162, 433762447),   // radioPup
    (174, 913943275),   // TIDAL
    (181, 401206431),   // Mixcloud
    (189, 997031541),   // SoundMachine
    (191, 646988353),   // Classical Archives
    (192, 638810714),   // focus@will
    (201, 510855668),   // Amazon Music
    (204, 1108187390),  // Apple Music
    (212, 383457673),   // Plex
    (221, 374048661),   // LivePhish+
    (222, 1032794422),  // nugs
    (223, 331279693),   // RauteMusik.FM
    (230, 1204567739),  // NTS Radio
    (232, 6443602613),  // Radioplayer
    (233, 414834813),   // Pocket Casts
    (235, 300548244),   // Sveriges Radio
    (237, 1328222763),  // storePlay
    (239, 379693831),   // Audible
    (254, 418987775),   // TuneIn
    (266, 536226743),   // Les Indés Radios
    (268, 520502858),   // myTuner Radio
    (270, 715886886),   // Relisten
    (271, 1014917700),  // IDAGIO
    (277, 401928833),   // NRK Radio
    (279, 1142951331),  // Global Player
    (284, 1017492454),  // YouTube Music
    (287, 1517888805),  // toníque
    (290, 433155921),   // DR LYD
    (294, 286225933),   // Radio Javan
    (295, 1114799709),  // Soundtrack
    (303, 1488977981),  // Sonos Radio
    (306, 1093514778),  // Atmosphere by Kollekt.fm
    (307, 386177450),   // Bookmate
    (308, 517818306),   // Radio Paradise
    (310, 536363915),   // iBroadcast
    (312, 1567598220),  // Radioshop
    (315, 1051277139),  // Convoy Network
    (317, 963677835),   // Yogi Tunes
    (322, 1249392784),  // Activaire
    (324, 1669214084),  // Piraten.FM
    (326, 323834741),   // Schlager Radio
    (329, 1203303622),  // Music Your Brand
    (330, 1575322634),  // Community Radio Plus
    (333, 418987775),   // TuneIn (New)
    (335, 1091128189),  // The Lot Radio
    (516, 406262816),   // SomaFM Radio
    (518, 921142874),   // Familystream
    (585, 310211433),   // Radio France
    (606, 891286267),   // Viaplay Radio
    (799, 6449823166),  // amidAudio
    (846, 1128488521),  // Download Player
    (861, 6745398522),  // Astiga
    (894, 380306026),   // 80er-Radio harmony
    (895, 380302929),   // HIT RADIO FFH
    (896, 380304433),   // planet radio
    (962, 331545934),   // Radio Paloma
    (976, 1604781788),  // Music Source
    (1099, 6757792004), // Melodial - Music For Retail
    (1412, 6743162929), // Reservatet.fm
    (1455, 6762364556), // Tonada
    (1607, 6760958247), // SoundNode Radio Player
];

#[derive(Clone)]
enum State {
    Fetching,
    /// The image's address, its bytes handed to egui.
    Ready(String),
    Missing,
}

pub struct Logos {
    ctx: egui::Context,
    dir: Option<PathBuf>,
    states: Arc<Mutex<HashMap<u32, State>>>,
}

impl Logos {
    pub fn new(ctx: egui::Context) -> Self {
        let dir = crate::library::data_file("logos");
        Self {
            ctx,
            dir,
            states: Arc::default(),
        }
    }

    /// The logo's image address once it is in; the first call fetches it.
    pub fn uri(&self, service: u32) -> Option<String> {
        let mut states = self.states.lock().unwrap_or_else(|e| e.into_inner());
        match states.get(&service) {
            Some(State::Ready(uri)) => return Some(uri.clone()),
            Some(_) => return None,
            None => {}
        }
        let Some(&(_, app)) = APPS.iter().find(|(id, _)| *id == service) else {
            states.insert(service, State::Missing);
            return None;
        };
        states.insert(service, State::Fetching);
        let ctx = self.ctx.clone();
        let file = self
            .dir
            .as_ref()
            .map(|dir| dir.join(format!("{service}.png")));
        let states = Arc::clone(&self.states);
        std::thread::spawn(move || {
            let state = match load(file, app) {
                Ok(bytes) => {
                    let uri = format!("bytes://logo-{service}.png");
                    ctx.include_bytes(uri.clone(), bytes);
                    State::Ready(uri)
                }
                Err(error) => {
                    log::warn!("logo du service {service} : {error}");
                    State::Missing
                }
            };
            states
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(service, state);
            ctx.request_repaint();
        });
        None
    }

    /// The logo in `rect`, its corners rounded like an app's icon; a
    /// plain tile with a neutral sign while it loads or if there is none.
    pub fn paint(&self, ui: &Ui, service: u32, rect: Rect) {
        let corner = egui::CornerRadius::same((rect.width() * 0.225).round() as u8);
        if let Some(uri) = self.uri(service) {
            egui::Image::new(uri)
                .texture_options(crate::widgets::SMOOTH)
                .corner_radius(corner)
                .paint_at(ui, rect);
            return;
        }
        let theme = tokens(ui.ctx());
        ui.painter().rect_filled(rect, corner, theme.muted);
        let side = (rect.width() * 0.55).round();
        Icon::Services.image(theme.muted_foreground, side).paint_at(
            ui,
            Rect::from_center_size(rect.center(), egui::Vec2::splat(side)),
        );
    }
}

/// The logo from the disk, else from the App Store, then kept on disk.
fn load(file: Option<PathBuf>, app: u64) -> Result<Vec<u8>, String> {
    if let Some(bytes) = file.as_ref().and_then(|f| std::fs::read(f).ok()) {
        return Ok(bytes);
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .into();
    let answer = agent
        .get(&format!("https://itunes.apple.com/lookup?id={app}"))
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    let url = artwork(&answer).ok_or("pas d'icône dans la réponse")?;
    let bytes = agent
        .get(&url)
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .read_to_vec()
        .map_err(|e| e.to_string())?;
    if let Some(file) = &file {
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(file, &bytes));
        if let Err(error) = written {
            log::warn!("logo pas gardé : {error}");
        }
    }
    Ok(bytes)
}

/// The icon at 128 pixels, as a PNG, from an App Store lookup's answer.
fn artwork(answer: &str) -> Option<String> {
    let key = "\"artworkUrl512\":\"";
    let start = answer.find(key)? + key.len();
    let end = start + answer[start..].find('"')?;
    let url = answer[start..end].replace("\\/", "/");
    let (base, _) = url.rsplit_once('/')?;
    Some(format!("{base}/128x128bb.png"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artwork_is_asked_at_128_as_png() {
        let answer = r#"{"results":[{"artworkUrl100":"https://a/100x100bb.jpg","artworkUrl512":"https://is1-ssl.mzstatic.com/image/thumb/Purple/v4/x/AppIcon.png/512x512bb.jpg","trackId":1}]}"#;
        assert_eq!(
            artwork(answer).as_deref(),
            Some("https://is1-ssl.mzstatic.com/image/thumb/Purple/v4/x/AppIcon.png/128x128bb.png")
        );
        assert_eq!(artwork("{}"), None);
    }

    #[test]
    fn every_service_has_one_app() {
        let mut ids: Vec<u32> = APPS.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), APPS.len());
    }
}
