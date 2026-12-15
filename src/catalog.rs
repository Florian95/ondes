//! What a player needs to play something from a music service: its
//! address and the DIDL-Lite metadata naming the account it plays from.
//! Built from a search result, or from an address heard earlier.

use std::collections::HashMap;

use crate::smapi::{Entry, Kind};
use crate::sonos::{Item, escape};

/// The household's account on a service, as its favourites use it: the
/// `sn` of their addresses and the `desc` of their metadata.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Account {
    pub serial: String,
    pub desc: String,
}

/// Each service's account, read from items that already play (the
/// favourites, the Sonos playlists). A service linked twice keeps the
/// account most of them use.
pub fn accounts<'a>(items: impl IntoIterator<Item = &'a Item>) -> HashMap<u32, Account> {
    let mut counts: HashMap<(u32, Account), usize> = HashMap::new();
    for item in items {
        let (Some(sid), Some(serial)) = (service_id(&item.uri), param(&item.uri, "sn")) else {
            continue;
        };
        let Some(desc) = between(&item.metadata, ">SA_RINCON", "</desc>") else {
            continue;
        };
        let account = Account {
            serial: serial.to_string(),
            desc: format!("SA_RINCON{desc}"),
        };
        *counts.entry((sid, account)).or_default() += 1;
    }
    let mut best: HashMap<u32, (usize, Account)> = HashMap::new();
    for ((sid, account), count) in counts {
        let better = best
            .get(&sid)
            .is_none_or(|(c, a)| (count, account.serial.as_str()) > (*c, a.serial.as_str()));
        if better {
            best.insert(sid, (count, account));
        }
    }
    best.into_iter().map(|(sid, (_, a))| (sid, a)).collect()
}

/// The account to play a service's items from: the household's, or for a
/// service no favourite uses, the anonymous one every player has.
pub fn account_for(accounts: &HashMap<u32, Account>, sid: u32) -> Account {
    accounts.get(&sid).cloned().unwrap_or_else(|| Account {
        serial: "0".into(),
        desc: format!("SA_RINCON{}_", service_type(sid)),
    })
}

/// How Sonos numbers a service in metadata: `sid × 256 + 7`.
fn service_type(sid: u32) -> u32 {
    sid * 256 + 7
}

pub fn service_id(uri: &str) -> Option<u32> {
    param(uri, "sid")?.parse().ok()
}

/// The service and the service's own id of a track, from its address:
/// `x-sonos-http:track%3a22136776%3a6.flac?sid=31` is Qobuz's
/// `track:22136776:6`.
pub fn track_id(uri: &str) -> Option<(u32, String)> {
    let service = service_id(uri)?;
    let (_, rest) = uri.split_once(':')?;
    let path = rest.split('?').next()?;
    let mut id = unquote(path);
    for extension in [".flac", ".mp3", ".mp4", ".m4a", ".ogg", ".aac", ".wav"] {
        if let Some(stem) = id.strip_suffix(extension) {
            id = stem.to_string();
            break;
        }
    }
    (!id.is_empty()).then_some((service, id))
}

/// Undoes `%xx` escapes.
fn unquote(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn param<'a>(uri: &'a str, name: &str) -> Option<&'a str> {
    let query = uri.split_once('?')?.1;
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let from = text.find(start)? + start.len();
    let to = from + text[from..].find(end)?;
    Some(&text[from..to])
}

/// What an address plays, which decides how it is started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playing {
    /// Albums and playlists: they go through the queue.
    Collection,
    /// Radios and inputs: they replace what plays, the queue cannot hold them.
    Stream,
    Track,
}

pub fn playing(uri: &str) -> Playing {
    if uri.starts_with("x-rincon-cpcontainer:")
        || uri.starts_with("file:///jffs/settings/savedqueues")
    {
        Playing::Collection
    } else if [
        "x-sonosapi-stream:",
        "x-sonosapi-hls:",
        "x-sonosapi-radio:",
        "x-rincon-mp3radio:",
        "aac:",
        "x-sonosapi-hls-static:",
        "x-rincon-stream:",
        "x-sonos-htastream:",
    ]
    .iter()
    .any(|scheme| uri.starts_with(scheme))
    {
        Playing::Stream
    } else {
        Playing::Track
    }
}

/// Percent-encodes everything but letters, digits and `-_.~`, as the
/// Sonos app does inside its addresses.
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The opening of the DIDL-Lite documents Sonos reads.
const DIDL_OPEN: &str = "<DIDL-Lite xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\" \
         xmlns:r=\"urn:schemas-rinconnetworks-com:metadata-1-0/\" \
         xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\">";

/// The metadata Sonos wants with an address from a service.
pub fn didl(id: &str, title: &str, class: &str, desc: &str) -> String {
    format!(
        "{DIDL_OPEN}\
         <item id=\"{}\" parentID=\"-1\" restricted=\"true\"><dc:title>{}</dc:title>\
         <upnp:class>{}</upnp:class><desc id=\"cdudn\" \
         nameSpace=\"urn:schemas-rinconnetworks-com:metadata-1-0/\">{}</desc></item></DIDL-Lite>",
        escape(id),
        escape(title),
        class,
        escape(desc)
    )
}

const TRACK: &str = "object.item.audioItem.musicTrack";
const BROADCAST: &str = "object.item.audioItem.audioBroadcast";
const ALBUM: &str = "object.container.album.musicAlbum";
const PLAYLIST: &str = "object.container.playlistContainer";

/// A search or browse result as something to play, when it can be.
pub fn from_entry(entry: &Entry, sid: u32, account: &Account) -> Option<Item> {
    let id = quote(&entry.id);
    let tail = format!("?sid={sid}&flags=8224&sn={}", account.serial);
    let (uri, didl_id, class) = match entry.kind {
        Kind::Track => {
            let uri = if sid == 9 || entry.id.starts_with("spotify:") {
                format!("x-sonos-spotify:{id}{tail}")
            } else {
                let extension = match entry.mime.as_str() {
                    "audio/flac" | "audio/x-flac" => ".flac",
                    "audio/mp4" | "audio/aac" | "audio/x-m4a" => ".mp4",
                    "audio/mpeg" | "audio/mp3" => ".mp3",
                    "audio/ogg" => ".ogg",
                    _ => "",
                };
                format!("x-sonos-http:{id}{extension}{tail}")
            };
            (uri, format!("10032020{id}"), TRACK)
        }
        Kind::Stream => {
            let scheme = if entry.mime.contains("mpegurl") {
                "x-sonosapi-hls"
            } else {
                "x-sonosapi-stream"
            };
            (
                format!("{scheme}:{id}{tail}"),
                format!("10092020{id}"),
                BROADCAST,
            )
        }
        Kind::Album | Kind::Playlist | Kind::Podcast | Kind::Folder if entry.can_play => {
            let (prefix, class) = if entry.kind == Kind::Album {
                ("1004206c", ALBUM)
            } else {
                ("1006206c", PLAYLIST)
            };
            let didl_id = format!("{prefix}{id}");
            (
                format!(
                    "x-rincon-cpcontainer:{didl_id}?sid={sid}&flags=8300&sn={}",
                    account.serial
                ),
                didl_id,
                class,
            )
        }
        _ => return None,
    };
    Some(Item {
        id: didl_id.clone(),
        title: entry.title.clone(),
        artist: entry.subtitle.clone(),
        album: String::new(),
        art: entry.art.clone(),
        metadata: didl(&didl_id, &entry.title, class, &account.desc),
        uri,
        description: String::new(),
        duration: entry.duration,
    })
}

/// The playing station or track, to keep as a favourite. A Spotify
/// track heard through Spotify Connect names the listener's own account
/// (`sn=5`); the favourite plays it from the household's, like the others.
pub fn to_keep(
    address: &str,
    title: &str,
    artist: &str,
    art: Option<&str>,
    accounts: &HashMap<u32, Account>,
) -> Item {
    if address.starts_with("x-sonos-spotify:")
        && let Some((sid, id)) = track_id(address)
    {
        let entry = Entry {
            id,
            title: title.to_string(),
            subtitle: artist.to_string(),
            art: art.map(str::to_string),
            kind: Kind::Track,
            ..Entry::default()
        };
        if let Some(item) = from_entry(&entry, sid, &account_for(accounts, sid)) {
            return item;
        }
    }
    from_address(address, title, artist, art, accounts)
}

/// The service and the service's own id of anything an address plays:
/// a track, or an album or a playlist behind the eight hex digits Sonos
/// puts before it (`1004206calbum%3a0634904077969` is `album:0634904077969`).
pub fn service_item(uri: &str) -> Option<(u32, String)> {
    let (service, id) = track_id(uri)?;
    let prefixed = uri.starts_with("x-rincon-cpcontainer:")
        && id.len() > 8
        && id.as_bytes()[..8].iter().all(u8::is_ascii_hexdigit);
    Some((service, if prefixed { id[8..].to_string() } else { id }))
}

/// A kept album or playlist as its service lists it, to open its page.
/// None for a track, a station or a Sonos playlist.
pub fn kept_page(item: &Item) -> Option<(u32, Entry)> {
    let (service, id) = service_item(&item.uri)?;
    // One word of the id says what it is: Qobuz's `album:0634904077969`,
    // Spotify's `spotify:user:NAME:playlist:ID`.
    let kind = id.split(':').find_map(|word| match word {
        "album" => Some(Kind::Album),
        "playlist" => Some(Kind::Playlist),
        _ => None,
    })?;
    Some((
        service,
        Entry {
            id,
            title: item.title.clone(),
            subtitle: item.artist.clone(),
            art: item.art.clone(),
            kind,
            container: true,
            can_play: true,
            ..Entry::default()
        },
    ))
}

/// A web page for something on its service, to share it: Spotify's and
/// Qobuz's, the two whose ids say what they are. None for the others.
pub fn share_link(id: &str) -> Option<String> {
    let parts: Vec<&str> = id.split(':').collect();
    let kinds = ["track", "album", "artist", "playlist"];
    match parts.as_slice() {
        // `spotify:track:ID`, or `spotify:user:NAME:playlist:ID`.
        ["spotify", .., kind, id]
            if kinds.contains(kind) || *kind == "episode" || *kind == "show" =>
        {
            Some(format!("https://open.spotify.com/{kind}/{id}"))
        }
        ["spotify", ..] => None,
        // Qobuz: `track:33933680:7` (its format after), `album:0634904077969`.
        [kind, id, ..] if kinds.contains(kind) && id.chars().all(|c| c.is_ascii_alphanumeric()) => {
            Some(format!("https://open.qobuz.com/{kind}/{id}"))
        }
        _ => None,
    }
}

/// Whether two addresses play the same thing, whatever their account,
/// their flags or the case of their escapes (`%3a`, `%3A`).
pub fn same_place(a: &str, b: &str) -> bool {
    let place = |uri: &str| unquote(uri.split('?').next().unwrap_or(uri));
    !a.is_empty() && place(a) == place(b)
}

/// An item as a Sonos favourite, in the DIDL-Lite the Sonos app writes:
/// the item's own metadata goes inside, escaped.
pub fn favorite(item: &Item) -> String {
    let scheme = item.uri.split(':').next().unwrap_or_default();
    let art = item
        .art
        .as_deref()
        .map(|art| format!("<upnp:albumArtURI>{}</upnp:albumArtURI>", escape(art)))
        .unwrap_or_default();
    format!(
        "{DIDL_OPEN}\
         <item id=\"\" parentID=\"FV:2\" restricted=\"false\"><dc:title>{}</dc:title>\
         <upnp:class>object.itemobject.item.sonos-favorite</upnp:class>\
         <res protocolInfo=\"{}:*:*:*\">{}</res>{art}<r:type>instantPlay</r:type>\
         <r:description>{}</r:description><r:resMD>{}</r:resMD></item></DIDL-Lite>",
        escape(&item.title),
        escape(scheme),
        escape(&item.uri),
        escape(&item.description),
        escape(&item.metadata)
    )
}

/// Something heard earlier, to play again from its address alone.
pub fn from_address(
    uri: &str,
    title: &str,
    artist: &str,
    art: Option<&str>,
    accounts: &HashMap<u32, Account>,
) -> Item {
    let desc = service_id(uri)
        .map(|sid| account_for(accounts, sid).desc)
        .unwrap_or_else(|| "RINCON_AssociatedZPUDN".into());
    // The item's id is the address's path, after its scheme, with the
    // prefix the Sonos app gives each kind.
    let path = uri
        .split_once(':')
        .map(|(_, rest)| rest.split('?').next().unwrap_or(rest))
        .unwrap_or_default();
    let (id, class) =
        if let Some(number) = uri.strip_prefix("file:///jffs/settings/savedqueues.rsq#") {
            (format!("SQ:{number}"), PLAYLIST)
        } else if uri.starts_with("x-rincon-cpcontainer:") {
            let class = if path.starts_with("1004") {
                ALBUM
            } else {
                PLAYLIST
            };
            (path.to_string(), class)
        } else if playing(uri) == Playing::Stream {
            (format!("10092020{path}"), BROADCAST)
        } else {
            let path =
                path.rsplit_once('.').map_or(
                    path,
                    |(stem, extension)| {
                        if extension.len() <= 4 { stem } else { path }
                    },
                );
            (format!("10032020{path}"), TRACK)
        };
    Item {
        id: id.clone(),
        title: title.to_string(),
        artist: artist.to_string(),
        album: String::new(),
        art: art.map(str::to_string),
        uri: uri.to_string(),
        metadata: didl(&id, title, class, &desc),
        description: String::new(),
        duration: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn favourite(uri: &str, desc: &str) -> Item {
        Item {
            uri: uri.into(),
            metadata: format!(
                "<DIDL-Lite><item><desc id=\"cdudn\">{desc}</desc></item></DIDL-Lite>"
            ),
            ..Item::default()
        }
    }

    #[test]
    fn the_account_most_favourites_use_wins() {
        let items = [
            favourite(
                "x-rincon-cpcontainer:a?sid=31&flags=1&sn=12",
                "SA_RINCON7943_X_#Svc7943-aa-Token",
            ),
            favourite(
                "x-sonos-http:b.flac?sid=31&flags=1&sn=13",
                "SA_RINCON7943_X_#Svc7943-bb-Token",
            ),
            favourite(
                "x-rincon-cpcontainer:c?sid=31&flags=1&sn=13",
                "SA_RINCON7943_X_#Svc7943-bb-Token",
            ),
            favourite(
                "x-sonosapi-stream:s?sid=585&flags=1&sn=10",
                "SA_RINCON149767_",
            ),
        ];
        let accounts = accounts(&items);
        assert_eq!(accounts[&31].serial, "13");
        assert_eq!(accounts[&31].desc, "SA_RINCON7943_X_#Svc7943-bb-Token");
        assert_eq!(accounts[&585].desc, "SA_RINCON149767_");
        assert_eq!(account_for(&accounts, 9).desc, "SA_RINCON2311_");
    }

    #[test]
    fn a_station_found_by_search_plays_as_a_stream() {
        let entry = Entry {
            id: "station:FIP_JAZZ".into(),
            title: "FIP Jazz".into(),
            kind: Kind::Stream,
            mime: "audio/aac".into(),
            can_play: true,
            ..Entry::default()
        };
        let account = Account {
            serial: "10".into(),
            desc: "SA_RINCON149767_".into(),
        };
        let item = from_entry(&entry, 585, &account).unwrap();
        assert_eq!(
            item.uri,
            "x-sonosapi-stream:station%3AFIP_JAZZ?sid=585&flags=8224&sn=10"
        );
        assert!(item.metadata.contains("id=\"10092020station%3AFIP_JAZZ\""));
        assert!(item.metadata.contains(">SA_RINCON149767_</desc>"));
        assert_eq!(playing(&item.uri), Playing::Stream);
    }

    #[test]
    fn a_track_is_named_from_its_address() {
        assert_eq!(
            track_id("x-sonos-http:track%3a22136776%3a6.flac?sid=31&flags=8232&sn=13"),
            Some((31, "track:22136776:6".into()))
        );
        assert_eq!(
            track_id(
                "x-sonos-spotify:spotify%3atrack%3a6nyVIy2IC3u4AUr6Gah6w3?sid=9&flags=8232&sn=7"
            ),
            Some((9, "spotify:track:6nyVIy2IC3u4AUr6Gah6w3".into()))
        );
        assert_eq!(
            track_id("x-rincon-mp3radio://icecast.radiofrance.fr/fip.aac"),
            None
        );
    }

    #[test]
    fn an_artist_is_browsed_not_played() {
        let entry = Entry {
            kind: Kind::Artist,
            ..Entry::default()
        };
        assert!(from_entry(&entry, 31, &account_for(&HashMap::new(), 31)).is_none());
    }

    #[test]
    fn a_queued_track_plays_again_from_its_address() {
        let accounts = HashMap::from([(
            31,
            Account {
                serial: "13".into(),
                desc: "SA_RINCON7943_X_#Svc7943-bb-Token".into(),
            },
        )]);
        let item = from_address(
            "x-sonos-http:track%3a36479429%3a6.flac?sid=31&flags=8232&sn=13",
            "Particles",
            "Ólafur Arnalds",
            None,
            &accounts,
        );
        assert!(
            item.metadata
                .contains("id=\"10032020track%3a36479429%3a6\"")
        );
        assert!(item.metadata.contains("Svc7943-bb-Token"));
        assert_eq!(playing(&item.uri), Playing::Track);
        let list = from_address(
            "x-rincon-cpcontainer:1006206cspotify%3Aplaylist%3Aabc?sid=9&flags=8300&sn=2",
            "Basile calme",
            "",
            None,
            &accounts,
        );
        assert!(
            list.metadata
                .contains("id=\"1006206cspotify%3Aplaylist%3Aabc\"")
        );
        assert_eq!(playing(&list.uri), Playing::Collection);
    }

    #[test]
    fn quoting_keeps_only_safe_characters() {
        assert_eq!(quote("track:1 2/é"), "track%3A1%202%2F%C3%A9");
    }

    #[test]
    fn a_station_is_the_same_whatever_its_flags_and_escapes() {
        assert!(same_place(
            "x-sonosapi-stream:station%3aFIP?sid=585&flags=8232&sn=10",
            "x-sonosapi-stream:station%3AFIP?sid=585&flags=8292&sn=10",
        ));
        assert!(!same_place(
            "x-sonosapi-stream:station%3aFIP?sid=585",
            "x-sonosapi-stream:station%3aFIP_CULTES?sid=585",
        ));
        assert!(!same_place("", ""));
    }

    #[test]
    fn links_name_the_thing_on_its_service() {
        let link = |uri: &str| service_item(uri).and_then(|(_, id)| share_link(&id));
        assert_eq!(
            link("x-sonos-spotify:spotify%3atrack%3a2kRFrWaLWiKq48YYVdGcm8?sid=9&flags=8224&sn=2")
                .as_deref(),
            Some("https://open.spotify.com/track/2kRFrWaLWiKq48YYVdGcm8")
        );
        assert_eq!(
            link("x-rincon-cpcontainer:1004206cspotify%3aalbum%3a6GjwtEZcfenmOf6l18N7T7?sid=9&flags=8300&sn=2")
                .as_deref(),
            Some("https://open.spotify.com/album/6GjwtEZcfenmOf6l18N7T7")
        );
        assert_eq!(
            link("x-rincon-cpcontainer:1006206cspotify%3auser%3aflo%3aplaylist%3a4nwraBsKCSPIslOKj9532e?sid=9")
                .as_deref(),
            Some("https://open.spotify.com/playlist/4nwraBsKCSPIslOKj9532e")
        );
        assert_eq!(
            link("x-sonos-http:track%3a33933680%3a7.flac?sid=31&flags=8224&sn=1").as_deref(),
            Some("https://open.qobuz.com/track/33933680")
        );
        assert_eq!(
            link("x-rincon-cpcontainer:1004206calbum%3a0634904077969?sid=31&flags=8300&sn=1")
                .as_deref(),
            Some("https://open.qobuz.com/album/0634904077969")
        );
        assert_eq!(
            share_link("artist:43840").as_deref(),
            Some("https://open.qobuz.com/artist/43840")
        );
        // A station, a Connect session, a podcast: nothing to share.
        assert_eq!(
            link("x-sonosapi-stream:station%3aFIP?sid=585&flags=8232&sn=10"),
            None
        );
        assert_eq!(
            link("x-sonos-vli:RINCON_000E58A0B1C201400:2,spotify:00000000000000000000000000000000"),
            None
        );
        assert_eq!(
            share_link("podcast:cb2998d9-324d-482e-a2b8-6bce486d5df4"),
            None
        );
    }

    #[test]
    fn an_album_kept_in_the_sonos_app_is_the_one_found_in_a_search() {
        let entry = Entry {
            id: "album:0634904077969".into(),
            title: "OK Computer".into(),
            kind: Kind::Album,
            can_play: true,
            container: true,
            ..Entry::default()
        };
        let account = Account {
            serial: "1".into(),
            desc: "SA_RINCON7943_X".into(),
        };
        let found = from_entry(&entry, 31, &account).expect("an album plays");
        // As the Sonos app keeps it: its own flags and upper-case escapes.
        assert!(same_place(
            "x-rincon-cpcontainer:1004206calbum%3A0634904077969?sid=31&flags=108&sn=3",
            &found.uri
        ));
    }

    #[test]
    fn a_kept_album_or_playlist_has_a_page_on_its_service() {
        let kept = |uri: &str| Item {
            title: "OK Computer".into(),
            artist: "Radiohead".into(),
            art: Some("https://x/ok.jpg".into()),
            uri: uri.into(),
            ..Item::default()
        };
        // As the Sonos app keeps it: its own flags and upper-case escapes.
        assert_eq!(
            kept_page(&kept(
                "x-rincon-cpcontainer:1004206calbum%3A0634904077969?sid=31&flags=108&sn=3"
            )),
            Some((
                31,
                Entry {
                    id: "album:0634904077969".into(),
                    title: "OK Computer".into(),
                    subtitle: "Radiohead".into(),
                    art: Some("https://x/ok.jpg".into()),
                    kind: Kind::Album,
                    container: true,
                    can_play: true,
                    ..Entry::default()
                }
            ))
        );
        let page = |uri: &str| kept_page(&kept(uri)).map(|(service, entry)| (service, entry.kind));
        assert_eq!(
            page(
                "x-rincon-cpcontainer:1006206cspotify%3auser%3aflo%3aplaylist%3a4nwraBsKCSPIslOKj9532e?sid=9"
            ),
            Some((9, Kind::Playlist))
        );
        assert_eq!(
            page("x-rincon-cpcontainer:1006206cplaylist%3a2734519?sid=31&flags=8300&sn=1"),
            Some((31, Kind::Playlist))
        );
        // A station, a track and a Sonos playlist have no page.
        assert_eq!(
            page("x-sonosapi-stream:station%3aFIP?sid=585&flags=8232&sn=10"),
            None
        );
        assert_eq!(
            page("x-sonos-http:track%3a33933680%3a7.flac?sid=31&flags=8224&sn=1"),
            None
        );
        assert_eq!(page("file:///jffs/settings/savedqueues.rsq#3"), None);
    }

    #[test]
    fn a_spotify_connect_track_is_kept_on_the_household_account() {
        let accounts = HashMap::from([(
            9,
            Account {
                serial: "2".into(),
                desc: "SA_RINCON2311_X_#Svc2311-0-Token".into(),
            },
        )]);
        let item = to_keep(
            "x-sonos-spotify:spotify:track:5eDCrIStzolNnX4KJikQg9?sid=9&flags=0&sn=5",
            "des excuses",
            "Pomme",
            None,
            &accounts,
        );
        assert_eq!(
            item.uri,
            "x-sonos-spotify:spotify%3Atrack%3A5eDCrIStzolNnX4KJikQg9?sid=9&flags=8224&sn=2"
        );
        assert!(item.metadata.contains("SA_RINCON2311_X_#Svc2311-0-Token"));
    }

    #[test]
    fn a_favorite_carries_the_item_and_its_metadata() {
        let item = Item {
            title: "FIP & co".into(),
            uri: "x-sonosapi-stream:station%3aFIP?sid=585&flags=8232&sn=10".into(),
            art: Some("https://x/fip.jpg?a=1&b=2".into()),
            description: "Radio France".into(),
            metadata: didl(
                "10092020station%3aFIP",
                "FIP & co",
                BROADCAST,
                "SA_RINCON149767_",
            ),
            ..Item::default()
        };
        let xml = favorite(&item);
        let document = roxmltree::Document::parse(&xml).expect("the favourite is XML");
        let text = |name: &str| {
            document
                .descendants()
                .find(|n| n.tag_name().name() == name)
                .and_then(|n| n.text())
                .unwrap_or_default()
                .to_string()
        };
        assert_eq!(text("title"), "FIP & co");
        assert_eq!(text("res"), item.uri);
        assert_eq!(text("albumArtURI"), "https://x/fip.jpg?a=1&b=2");
        assert_eq!(text("description"), "Radio France");
        assert_eq!(text("resMD"), item.metadata);
        assert_eq!(
            document
                .descendants()
                .find(|n| n.tag_name().name() == "res")
                .and_then(|n| n.attribute("protocolInfo")),
            Some("x-sonosapi-stream:*:*:*")
        );
    }
}
