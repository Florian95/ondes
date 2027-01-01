//! Talking to Sonos players on the local network: SSDP discovery and the
//! UPnP SOAP actions the app uses, each a blocking call with a short
//! timeout. Only the engine's worker thread calls these.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

const AV_TRANSPORT: (&str, &str) = ("/MediaRenderer/AVTransport/Control", "AVTransport");
const RENDERING: (&str, &str) = (
    "/MediaRenderer/RenderingControl/Control",
    "RenderingControl",
);
const GROUP_RENDERING: (&str, &str) = (
    "/MediaRenderer/GroupRenderingControl/Control",
    "GroupRenderingControl",
);
const CONTENT: (&str, &str) = ("/MediaServer/ContentDirectory/Control", "ContentDirectory");
const TOPOLOGY: (&str, &str) = ("/ZoneGroupTopology/Control", "ZoneGroupTopology");
const DEVICE: (&str, &str) = ("/DeviceProperties/Control", "DeviceProperties");
const SYSTEM: (&str, &str) = ("/SystemProperties/Control", "SystemProperties");
const MUSIC_SERVICES: (&str, &str) = ("/MusicServices/Control", "MusicServices");

pub type Result<T> = std::result::Result<T, String>;

/// A player as the topology lists it.
#[derive(Clone, Debug)]
pub struct Member {
    pub uuid: String,
    pub name: String,
    pub ip: String,
    /// The second speaker of a stereo pair, or a sub or surround satellite.
    pub invisible: bool,
    /// How many speakers play as this room: 2 for a stereo pair.
    pub speakers: usize,
    /// The addresses of the players that make the room: itself, the other
    /// speaker of a stereo pair, a home theatre's sub and surrounds.
    pub players: Vec<String>,
    /// A portable speaker's battery (Move, Roam).
    pub battery: Option<Battery>,
    /// A sub is paired to it.
    pub sub: bool,
    /// A home theatre's rear speakers are paired to it.
    pub surrounds: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    /// Percent.
    pub level: u8,
    pub charging: bool,
}

/// A portable player's battery, from its `MoreInfo` in the topology:
/// `RawBattPct:100,BattPct:100,BattChg:CHARGING,BattTmp:22`.
fn parse_battery(info: &str) -> Option<Battery> {
    let value = |key: &str| {
        info.split(',')
            .find_map(|part| part.strip_prefix(key)?.strip_prefix(':'))
    };
    Some(Battery {
        level: value("BattPct")?.parse::<u8>().ok()?.min(100),
        charging: value("BattChg") == Some("CHARGING"),
    })
}

/// A group as the topology lists it: its coordinator first.
#[derive(Clone, Debug)]
pub struct TopologyGroup {
    pub members: Vec<Member>,
}

/// One entry of a queue, a favourite or a playlist (DIDL-Lite item).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art: Option<String>,
    pub uri: String,
    /// The metadata Sonos wants back when this item is played.
    pub metadata: String,
    /// What the service calls it ("Liste de lecture Qobuz", "TuneIn").
    pub description: String,
    pub duration: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Position {
    pub track: u32,
    pub duration: Option<u32>,
    pub elapsed: Option<u32>,
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art: Option<String>,
    /// What a radio says it is playing ("Artiste - Titre").
    pub stream_content: String,
    /// The address in the track's metadata: through Spotify Connect, the
    /// track's own (`x-sonos-spotify:…`) where `uri` names the session.
    pub res: String,
    /// What the player says of the stream: `bd:16,sr:44100,c:0,l:1,d:0`.
    pub stream_info: String,
}

#[derive(Clone, Debug, Default)]
pub struct Media {
    pub uri: String,
    /// The station's or the source's name.
    pub title: String,
    /// The station's logo: a group playing a radio's bare stream has
    /// none on its track.
    pub art: Option<String>,
}

#[derive(Clone)]
pub struct Client {
    agent: ureq::Agent,
}

/// "Play sur 192.168.1.2 : …" or "Play on 192.168.1.2: …", as a player's
/// error reads on screen.
fn failure(action: &str, ip: &str, what: impl std::fmt::Display) -> String {
    match crate::i18n::lang() {
        crate::i18n::Lang::Fr => format!("{action} sur {ip} : {what}"),
        crate::i18n::Lang::En => format!("{action} on {ip}: {what}"),
    }
}

/// What an addition did to a queue.
#[derive(Debug, PartialEq)]
pub struct Added {
    /// The number of the first track added.
    pub first: u32,
    pub count: u32,
    /// How many tracks the queue held before.
    pub before: u32,
}

/// The UPnP error code of a refusal (`<errorCode>711</errorCode>`).
fn fault(body: &str) -> Option<u32> {
    let start = body.find("<errorCode>")? + "<errorCode>".len();
    let end = start + body[start..].find("</errorCode>")?;
    body[start..end].trim().parse().ok()
}

/// The code an error carries when the player declined the action; none
/// when the player is out of reach.
pub fn refusal(error: &str) -> Option<u32> {
    let (_, code) = error.rsplit_once("(code ")?;
    code.strip_suffix(')')?.parse().ok()
}

/// How long a player may take to answer. To load or start something it
/// first asks the music service, and gives up after some ten seconds.
/// Handing a group over takes two seconds on a good day.
fn patience(action: &str) -> Duration {
    match action {
        "SetAVTransportURI" | "AddURIToQueue" | "Play" | "DelegateGroupCoordinationTo" => {
            Duration::from_secs(12)
        }
        _ => Duration::from_millis(2500),
    }
}

impl Client {
    pub fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_millis(2500)))
            .timeout_global(Some(Duration::from_millis(2500)))
            .build()
            .into();
        Self { agent }
    }

    fn call(
        &self,
        ip: &str,
        (path, service): (&str, &str),
        action: &str,
        args: &[(&str, &str)],
    ) -> Result<String> {
        let mut body = String::with_capacity(512);
        for (name, value) in args {
            body.push_str(&format!("<{name}>{}</{name}>", escape(value)));
        }
        let envelope = format!(
            "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
             s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
             <u:{action} xmlns:u=\"urn:schemas-upnp-org:service:{service}:1\">{body}</u:{action}>\
             </s:Body></s:Envelope>"
        );
        let url = format!("http://{ip}:1400{path}");
        // A refusal comes as a 500 whose body says why: read it.
        let mut response = self
            .agent
            .post(&url)
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(patience(action)))
            .build()
            .header("Content-Type", "text/xml; charset=\"utf-8\"")
            .header(
                "SOAPACTION",
                &format!("\"urn:schemas-upnp-org:service:{service}:1#{action}\""),
            )
            .send(envelope)
            .map_err(|error| failure(action, ip, error))?;
        let status = response.status();
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|error| failure(action, ip, error))?;
        if status.is_success() {
            return Ok(text);
        }
        let code = fault(&text).unwrap_or(status.as_u16().into());
        let refused = crate::i18n::l("refusé par Sonos", "refused by Sonos");
        Err(failure(action, ip, format!("{refused} (code {code})")))
    }

    /// A call on instance 0, as most actions of the transport and the
    /// rendering take.
    fn instance(
        &self,
        ip: &str,
        svc: (&str, &str),
        action: &str,
        args: &[(&str, &str)],
    ) -> Result<String> {
        let mut all = vec![("InstanceID", "0")];
        all.extend_from_slice(args);
        self.call(ip, svc, action, &all)
    }

    /// [`Self::instance`] for an action whose answer does not matter.
    fn act(&self, ip: &str, svc: (&str, &str), action: &str, args: &[(&str, &str)]) -> Result<()> {
        self.instance(ip, svc, action, args).map(drop)
    }

    /// Downloads a file, such as a cover.
    pub fn fetch(&self, url: &str) -> Result<Vec<u8>> {
        let mut response = self.agent.get(url).call().map_err(|e| e.to_string())?;
        response
            .body_mut()
            .with_config()
            .limit(8 * 1024 * 1024)
            .read_to_vec()
            .map_err(|e| e.to_string())
    }

    // Topology

    /// The player's model as the Sonos app names it ("Era 100").
    pub fn model(&self, ip: &str) -> Result<String> {
        let bytes = self.fetch(&format!("http://{ip}:1400/xml/device_description.xml"))?;
        parse_model(&String::from_utf8_lossy(&bytes))
            .ok_or_else(|| format!("modèle de {ip} illisible"))
    }

    pub fn topology(&self, ip: &str) -> Result<Vec<TopologyGroup>> {
        let xml = self.call(ip, TOPOLOGY, "GetZoneGroupState", &[])?;
        let state = field(&xml, "ZoneGroupState").ok_or("réponse de topologie vide")?;
        parse_topology(&state)
    }

    // Transport

    pub fn transport_state(&self, ip: &str) -> Result<String> {
        let xml = self.instance(ip, AV_TRANSPORT, "GetTransportInfo", &[])?;
        Ok(field(&xml, "CurrentTransportState").unwrap_or_default())
    }

    pub fn position(&self, ip: &str) -> Result<Position> {
        let xml = self.instance(ip, AV_TRANSPORT, "GetPositionInfo", &[])?;
        let mut position = Position {
            track: num(&xml, "Track"),
            duration: field(&xml, "TrackDuration").and_then(|t| clock(&t)),
            elapsed: field(&xml, "RelTime").and_then(|t| clock(&t)),
            uri: field(&xml, "TrackURI").unwrap_or_default(),
            ..Position::default()
        };
        let meta = field(&xml, "TrackMetaData").unwrap_or_default();
        position.stream_info = field(&meta, "streamInfo").unwrap_or_default();
        if let Some(item) = parse_didl(&meta).into_iter().next() {
            position.title = item.title;
            position.artist = item.artist;
            position.album = item.album;
            position.art = item.art;
            position.stream_content = item.description;
            position.res = item.uri;
        }
        Ok(position)
    }

    pub fn media(&self, ip: &str) -> Result<Media> {
        let xml = self.instance(ip, AV_TRANSPORT, "GetMediaInfo", &[])?;
        let item = field(&xml, "CurrentURIMetaData")
            .and_then(|meta| parse_didl(&meta).into_iter().next())
            .unwrap_or_default();
        Ok(Media {
            uri: field(&xml, "CurrentURI").unwrap_or_default(),
            title: item.title,
            art: item.art,
        })
    }

    pub fn play_mode(&self, ip: &str) -> Result<String> {
        let xml = self.instance(ip, AV_TRANSPORT, "GetTransportSettings", &[])?;
        Ok(field(&xml, "PlayMode").unwrap_or_else(|| "NORMAL".into()))
    }

    pub fn crossfade(&self, ip: &str) -> Result<bool> {
        let xml = self.instance(ip, AV_TRANSPORT, "GetCrossfadeMode", &[])?;
        Ok(field(&xml, "CrossfadeMode").as_deref() == Some("1"))
    }

    pub fn sleep_timer(&self, ip: &str) -> Result<Option<u32>> {
        let xml = self.instance(ip, AV_TRANSPORT, "GetRemainingSleepTimerDuration", &[])?;
        Ok(field(&xml, "RemainingSleepTimerDuration").and_then(|t| clock(&t)))
    }

    pub fn transport(&self, ip: &str, action: &str) -> Result<()> {
        let args: &[(&str, &str)] = if action == "Play" {
            &[("Speed", "1")]
        } else {
            &[]
        };
        self.act(ip, AV_TRANSPORT, action, args)
    }

    pub fn seek(&self, ip: &str, unit: &str, target: &str) -> Result<()> {
        self.act(
            ip,
            AV_TRANSPORT,
            "Seek",
            &[("Unit", unit), ("Target", target)],
        )
    }

    pub fn set_play_mode(&self, ip: &str, mode: &str) -> Result<()> {
        self.act(ip, AV_TRANSPORT, "SetPlayMode", &[("NewPlayMode", mode)])
    }

    pub fn set_crossfade(&self, ip: &str, on: bool) -> Result<()> {
        self.act(
            ip,
            AV_TRANSPORT,
            "SetCrossfadeMode",
            &[("CrossfadeMode", flag(on))],
        )
    }

    /// Stops after `minutes`, or cancels the timer when `None`.
    pub fn set_sleep_timer(&self, ip: &str, minutes: Option<u32>) -> Result<()> {
        let duration = minutes
            .map(|m| format!("{:02}:{:02}:00", m / 60, m % 60))
            .unwrap_or_default();
        self.act(
            ip,
            AV_TRANSPORT,
            "ConfigureSleepTimer",
            &[("NewSleepTimerDuration", &duration)],
        )
    }

    pub fn set_uri(&self, ip: &str, uri: &str, metadata: &str) -> Result<()> {
        self.act(
            ip,
            AV_TRANSPORT,
            "SetAVTransportURI",
            &[("CurrentURI", uri), ("CurrentURIMetaData", metadata)],
        )
    }

    pub fn clear_queue(&self, ip: &str) -> Result<()> {
        self.act(ip, AV_TRANSPORT, "RemoveAllTracksFromQueue", &[])
    }

    /// Adds to the queue at its end, or right after `after` when given.
    pub fn enqueue(
        &self,
        ip: &str,
        uri: &str,
        metadata: &str,
        after: Option<u32>,
    ) -> Result<Added> {
        let (first, next) = match after {
            Some(track) => ((track + 1).to_string(), "1"),
            None => ("0".to_string(), "0"),
        };
        let xml = self.instance(
            ip,
            AV_TRANSPORT,
            "AddURIToQueue",
            &[
                ("EnqueuedURI", uri),
                ("EnqueuedURIMetaData", metadata),
                ("DesiredFirstTrackNumberEnqueued", &first),
                ("EnqueueAsNext", next),
            ],
        )?;
        Ok(parse_added(&xml))
    }

    /// Removes the queue's first `count` tracks.
    pub fn remove_first(&self, ip: &str, count: u32) -> Result<()> {
        self.act(
            ip,
            AV_TRANSPORT,
            "RemoveTrackRangeFromQueue",
            &[
                ("UpdateID", "0"),
                ("StartingIndex", "1"),
                ("NumberOfTracks", &count.to_string()),
            ],
        )
    }

    pub fn remove_from_queue(&self, ip: &str, track: u32) -> Result<()> {
        self.act(
            ip,
            AV_TRANSPORT,
            "RemoveTrackFromQueue",
            &[("ObjectID", &format!("Q:0/{track}")), ("UpdateID", "0")],
        )
    }

    /// What a soundbar's TV input receives, as a code (`HTAudioIn`).
    pub fn tv_input(&self, ip: &str) -> Result<u32> {
        let xml = self.call(ip, DEVICE, "GetZoneInfo", &[])?;
        field(&xml, "HTAudioIn")
            .and_then(|code| code.trim().parse().ok())
            .ok_or_else(|| format!("entrée télé de {ip} illisible"))
    }

    /// Moves the queue's track `track` (from 1) before the one that is
    /// `before` now; one past the end puts it last.
    pub fn move_in_queue(&self, ip: &str, track: u32, before: u32) -> Result<()> {
        self.act(
            ip,
            AV_TRANSPORT,
            "ReorderTracksInQueue",
            &[
                ("StartingIndex", &track.to_string()),
                ("NumberOfTracks", "1"),
                ("InsertBefore", &before.to_string()),
                ("UpdateID", "0"),
            ],
        )
    }

    /// Saves the queue as a Sonos playlist.
    pub fn save_queue(&self, ip: &str, title: &str) -> Result<()> {
        self.act(
            ip,
            AV_TRANSPORT,
            "SaveQueue",
            &[("Title", title), ("ObjectID", "")],
        )
    }

    /// Joins the group whose coordinator is `coordinator`.
    pub fn join(&self, ip: &str, coordinator: &str) -> Result<()> {
        self.set_uri(ip, &format!("x-rincon:{coordinator}"), "")
    }

    pub fn leave(&self, ip: &str) -> Result<()> {
        self.act(ip, AV_TRANSPORT, "BecomeCoordinatorOfStandaloneGroup", &[])
    }

    /// Hands what a group plays, its queue and place included, to another
    /// room of the group, and takes the coordinator out of it.
    pub fn hand_over(&self, ip: &str, to: &str) -> Result<()> {
        let args = [("NewCoordinator", to), ("RejoinGroup", "0")];
        let with_source = [args[0], args[1], ("ClearSource", "0")];
        // Recent players ask for ClearSource, older ones do not know it.
        self.act(
            ip,
            AV_TRANSPORT,
            "DelegateGroupCoordinationTo",
            &with_source,
        )
        .or_else(|error| match refusal(&error) {
            Some(_) => self.act(ip, AV_TRANSPORT, "DelegateGroupCoordinationTo", &args),
            None => Err(error),
        })
    }

    // Rendering

    pub fn volume(&self, ip: &str) -> Result<u8> {
        let xml = self.instance(ip, RENDERING, "GetVolume", &[("Channel", "Master")])?;
        Ok(num(&xml, "CurrentVolume"))
    }

    pub fn mute(&self, ip: &str) -> Result<bool> {
        let xml = self.instance(ip, RENDERING, "GetMute", &[("Channel", "Master")])?;
        Ok(field(&xml, "CurrentMute").as_deref() == Some("1"))
    }

    pub fn set_volume(&self, ip: &str, volume: u8) -> Result<()> {
        self.act(
            ip,
            RENDERING,
            "SetVolume",
            &[
                ("Channel", "Master"),
                ("DesiredVolume", &volume.to_string()),
            ],
        )
    }

    pub fn set_mute(&self, ip: &str, mute: bool) -> Result<()> {
        self.act(
            ip,
            RENDERING,
            "SetMute",
            &[("Channel", "Master"), ("DesiredMute", flag(mute))],
        )
    }

    pub fn group_volume(&self, ip: &str) -> Result<u8> {
        let xml = self.instance(ip, GROUP_RENDERING, "GetGroupVolume", &[])?;
        Ok(num(&xml, "CurrentVolume"))
    }

    /// Sets a group's volume, keeping the rooms' balance, as the Sonos
    /// app does.
    pub fn set_group_volume(&self, ip: &str, volume: u8) -> Result<()> {
        self.act(ip, GROUP_RENDERING, "SnapshotGroupVolume", &[])?;
        self.act(
            ip,
            GROUP_RENDERING,
            "SetGroupVolume",
            &[("DesiredVolume", &volume.to_string())],
        )
    }

    pub fn set_group_mute(&self, ip: &str, mute: bool) -> Result<()> {
        self.act(
            ip,
            GROUP_RENDERING,
            "SetGroupMute",
            &[("DesiredMute", flag(mute))],
        )
    }

    /// Reads a tone setting: `GetBass`, `GetTreble` or `GetLoudness`.
    pub fn tone(&self, ip: &str, action: &str) -> Result<i32> {
        let args: &[(&str, &str)] = if action == "GetLoudness" {
            &[("Channel", "Master")]
        } else {
            &[]
        };
        let xml = self.instance(ip, RENDERING, action, args)?;
        let name = match action {
            "GetBass" => "CurrentBass",
            "GetTreble" => "CurrentTreble",
            _ => "CurrentLoudness",
        };
        Ok(num(&xml, name))
    }

    /// Sets a tone level: `kind` is `Bass` or `Treble`.
    pub fn set_tone(&self, ip: &str, kind: &str, level: i32) -> Result<()> {
        self.act(
            ip,
            RENDERING,
            &format!("Set{kind}"),
            &[(&format!("Desired{kind}"), &level.to_string())],
        )
    }

    /// Renames the room a player makes, for every Sonos app. Its icon
    /// and settings are sent back as they are.
    pub fn rename_room(&self, ip: &str, name: &str) -> Result<()> {
        let xml = self.call(ip, DEVICE, "GetZoneAttributes", &[])?;
        let icon = field(&xml, "CurrentIcon").unwrap_or_default();
        let configuration = field(&xml, "CurrentConfiguration").unwrap_or_default();
        let mut args = vec![
            ("DesiredZoneName", name),
            ("DesiredIcon", icon.as_str()),
            ("DesiredConfiguration", configuration.as_str()),
        ];
        // Only recent players know it.
        let target = field(&xml, "CurrentTargetRoomName");
        if let Some(target) = &target {
            args.push(("DesiredTargetRoomName", target.as_str()));
        }
        self.call(ip, DEVICE, "SetZoneAttributes", &args).map(drop)
    }

    pub fn set_loudness(&self, ip: &str, on: bool) -> Result<()> {
        self.act(
            ip,
            RENDERING,
            "SetLoudness",
            &[("Channel", "Master"), ("DesiredLoudness", flag(on))],
        )
    }

    /// A home theatre setting: `NightMode`, `DialogLevel` or `SubGain`.
    pub fn eq(&self, ip: &str, kind: &str) -> Result<i32> {
        let xml = self.instance(ip, RENDERING, "GetEQ", &[("EQType", kind)])?;
        Ok(num(&xml, "CurrentValue"))
    }

    pub fn set_eq(&self, ip: &str, kind: &str, value: i32) -> Result<()> {
        self.act(
            ip,
            RENDERING,
            "SetEQ",
            &[("EQType", kind), ("DesiredValue", &value.to_string())],
        )
    }

    // The house and its music services

    /// The household the players belong to, which music services link
    /// accounts to.
    pub fn household(&self, ip: &str) -> Result<String> {
        let xml = self.call(ip, DEVICE, "GetHouseholdID", &[])?;
        field(&xml, "CurrentHouseholdID")
            .ok_or_else(|| crate::i18n::l("foyer Sonos inconnu", "unknown Sonos household").into())
    }

    /// The serial the Sonos app gives music services as its device.
    pub fn serial(&self, ip: &str) -> Result<String> {
        let xml = self.call(
            ip,
            SYSTEM,
            "GetString",
            &[("VariableName", "R_TrialZPSerial")],
        )?;
        field(&xml, "StringValue").ok_or_else(|| {
            crate::i18n::l("numéro de série inconnu", "unknown serial number").into()
        })
    }

    /// Every music service the players know, as their XML list.
    pub fn music_services(&self, ip: &str) -> Result<String> {
        let xml = self.call(ip, MUSIC_SERVICES, "ListAvailableServices", &[])?;
        field(&xml, "AvailableServiceDescriptorList")
            .ok_or_else(|| crate::i18n::l("liste des services vide", "empty services list").into())
    }

    // Content

    /// Adds to the Sonos favourites, after the others. `elements` is the
    /// favourite's DIDL-Lite, from [`crate::catalog::favorite`].
    pub fn add_favorite(&self, ip: &str, elements: &str) -> Result<()> {
        self.call(
            ip,
            CONTENT,
            "CreateObject",
            &[("ContainerID", "FV:2"), ("Elements", elements)],
        )
        .map(drop)
    }

    /// Removes a Sonos favourite by its id (`FV:2/7`).
    pub fn remove_favorite(&self, ip: &str, id: &str) -> Result<()> {
        self.call(ip, CONTENT, "DestroyObject", &[("ObjectID", id)])
            .map(drop)
    }

    /// The children of a content directory object: `Q:0` for the queue,
    /// `FV:2` for the Sonos favourites, `SQ:` for the Sonos playlists.
    pub fn browse(&self, ip: &str, object: &str, count: u32) -> Result<Vec<Item>> {
        let xml = self.call(
            ip,
            CONTENT,
            "Browse",
            &[
                ("ObjectID", object),
                ("BrowseFlag", "BrowseDirectChildren"),
                ("Filter", "*"),
                ("StartingIndex", "0"),
                ("RequestedCount", &count.to_string()),
                ("SortCriteria", ""),
            ],
        )?;
        Ok(field(&xml, "Result")
            .map(|didl| parse_didl(&didl))
            .unwrap_or_default())
    }
}

/// Finds one player by SSDP and returns its address. The topology it
/// knows lists every other player.
///
/// The search goes out on every IPv4 interface: a Mac on two networks
/// (Ethernet and Wi-Fi, say) sends multicast on one of them only, which
/// may not be the speakers' one.
pub fn discover(timeout: Duration) -> Result<String> {
    let mut addresses: Vec<Ipv4Addr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|interface| !interface.is_loopback())
        .filter_map(|interface| match interface.ip() {
            std::net::IpAddr::V4(ip) => Some(ip),
            std::net::IpAddr::V6(_) => None,
        })
        .collect();
    addresses.push(Ipv4Addr::UNSPECIFIED);
    let sockets: Vec<UdpSocket> = addresses
        .into_iter()
        .filter_map(|ip| UdpSocket::bind((ip, 0)).ok())
        .filter(|socket| {
            socket
                .set_read_timeout(Some(Duration::from_millis(60)))
                .is_ok()
        })
        .collect();
    if sockets.is_empty() {
        return Err(crate::i18n::l("Pas de réseau.", "No network.").into());
    }
    let search = "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\n\
                  MX: 1\r\nST: urn:schemas-upnp-org:device:ZonePlayer:1\r\n\r\n";
    let target = SocketAddr::from((Ipv4Addr::new(239, 255, 255, 250), 1900));
    let started = Instant::now();
    let mut buffer = [0u8; 2048];
    while started.elapsed() < timeout {
        for socket in &sockets {
            // An interface without a route to the group refuses; the
            // others still search.
            let _ = socket.send_to(search.as_bytes(), target);
        }
        let round = Instant::now();
        while round.elapsed() < Duration::from_millis(1200) {
            for socket in &sockets {
                let Ok((len, from)) = socket.recv_from(&mut buffer) else {
                    continue;
                };
                let reply = String::from_utf8_lossy(&buffer[..len]);
                if reply.contains("Sonos") || reply.contains("ZonePlayer") {
                    return Ok(from.ip().to_string());
                }
            }
        }
    }
    Err(crate::i18n::l(
        "Aucune enceinte Sonos n'a répondu sur le réseau.",
        "No Sonos speaker answered on the network.",
    )
    .into())
}

/// `1` or `0`, as the players take a switch.
fn flag(on: bool) -> &'static str {
    if on { "1" } else { "0" }
}

/// A number in a SOAP response, 0 when absent or unreadable.
fn num<T: std::str::FromStr + Default>(xml: &str, name: &str) -> T {
    field(xml, name)
        .and_then(|v| v.parse().ok())
        .unwrap_or_default()
}

pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The first child of `node` named `name`.
pub(crate) fn child<'a, 'i>(
    node: roxmltree::Node<'a, 'i>,
    name: &str,
) -> Option<roxmltree::Node<'a, 'i>> {
    node.children().find(|c| c.tag_name().name() == name)
}

/// The text of `node`, trimmed; none when it is missing or empty.
pub(crate) fn content(node: Option<roxmltree::Node>) -> Option<String> {
    let text = node?.text()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// The text of the first element named `name` in a SOAP response, with
/// entities decoded (escaped XML inside comes back as XML).
fn field(xml: &str, name: &str) -> Option<String> {
    let document = roxmltree::Document::parse(xml).ok()?;
    let node = document
        .descendants()
        .find(|node| node.tag_name().name() == name)?;
    Some(node.text().unwrap_or_default().to_string())
}

/// `H:MM:SS` as seconds. Sonos reports `NOT_IMPLEMENTED` for radio.
fn clock(text: &str) -> Option<u32> {
    let mut seconds = 0u32;
    let mut parts = 0;
    for part in text.split(':') {
        seconds = seconds
            .checked_mul(60)?
            .checked_add(part.parse::<u32>().ok()?)?;
        parts += 1;
    }
    (parts >= 2).then_some(seconds)
}

fn parse_added(xml: &str) -> Added {
    let count = num(xml, "NumTracksAdded");
    Added {
        first: num(xml, "FirstTrackNumberEnqueued"),
        count,
        before: num::<u32>(xml, "NewQueueLength").saturating_sub(count),
    }
}

fn parse_topology(xml: &str) -> Result<Vec<TopologyGroup>> {
    let document = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let mut groups = Vec::new();
    for group in document
        .descendants()
        .filter(|n| n.tag_name().name() == "ZoneGroup")
    {
        let coordinator = group
            .attribute("Coordinator")
            .unwrap_or_default()
            .to_string();
        let nodes: Vec<_> = group
            .children()
            .filter(|n| n.tag_name().name() == "ZoneGroupMember")
            .collect();
        // Every player of the group by its UUID, the hidden ones too.
        let address: HashMap<&str, String> = nodes
            .iter()
            .map(|n| (n.attribute("UUID").unwrap_or_default(), host(*n)))
            .collect();
        let mut members: Vec<Member> = nodes
            .iter()
            .map(|n| {
                let ip = host(*n);
                let pair = n.attribute("ChannelMapSet").unwrap_or_default();
                let home_theatre = n.attribute("HTSatChanMapSet").unwrap_or_default();
                let uuid = n.attribute("UUID").unwrap_or_default();
                // The pair's other speaker, then the satellites.
                let mut players = vec![ip.clone()];
                players.extend(
                    pair.split(';')
                        .filter_map(|part| part.split(':').next())
                        .filter(|other| !other.is_empty() && *other != uuid)
                        .filter_map(|other| address.get(other).cloned()),
                );
                players.extend(
                    n.children()
                        .filter(|c| c.tag_name().name() == "Satellite")
                        .map(host),
                );
                Member {
                    players,
                    uuid: n.attribute("UUID").unwrap_or_default().to_string(),
                    name: n.attribute("ZoneName").unwrap_or_default().to_string(),
                    ip,
                    invisible: n.attribute("Invisible") == Some("1"),
                    battery: n.attribute("MoreInfo").and_then(parse_battery),
                    sub: plays(home_theatre, "SW") || plays(pair, "SW"),
                    surrounds: plays(home_theatre, "LR"),
                    speakers: if pair.is_empty() {
                        1
                    } else {
                        pair.split(';').count()
                    },
                }
            })
            .collect();
        // A group made only of invisible players (a lone sub) is no room.
        if members.iter().all(|m| m.invisible) {
            continue;
        }
        members.retain(|m| !m.invisible);
        // The coordinator first, then the others by name, so a group's
        // rooms keep their order from one read to the next.
        members.sort_by_key(|m| (m.uuid != coordinator, m.name.to_lowercase()));
        groups.push(TopologyGroup { members });
    }
    Ok(groups)
}

/// Whether a player of a channel map ("RINCON_B:LF,RF;RINCON_D:SW;
/// RINCON_E:LR;RINCON_F:RR") plays this channel: SW for a sub, LR for the
/// left rear speaker.
fn plays(map: &str, channel: &str) -> bool {
    map.split(';')
        .filter_map(|player| player.split(':').nth(1))
        .flat_map(|channels| channels.split(','))
        .any(|played| played == channel)
}

/// The address in a player's `Location`.
fn host(node: roxmltree::Node) -> String {
    node.attribute("Location")
        .unwrap_or_default()
        .trim_start_matches("http://")
        .split(':')
        .next()
        .unwrap_or_default()
        .to_string()
}

/// The model in a player's description: its short name ("Era 100"), or
/// the long one without the brand ("Sonos Era 100").
fn parse_model(xml: &str) -> Option<String> {
    let document = roxmltree::Document::parse(xml).ok()?;
    let text = |name: &str| content(document.descendants().find(|n| n.tag_name().name() == name));
    text("displayName")
        .or_else(|| text("modelName").map(|m| m.trim_start_matches("Sonos ").to_string()))
}

fn parse_didl(xml: &str) -> Vec<Item> {
    let Ok(document) = roxmltree::Document::parse(xml) else {
        return Vec::new();
    };
    document
        .root_element()
        .children()
        .filter(|n| matches!(n.tag_name().name(), "item" | "container"))
        .map(|node| {
            let text = |name: &str| {
                child(node, name)
                    .and_then(|c| c.text())
                    .unwrap_or_default()
                    .to_string()
            };
            let res = child(node, "res");
            let artist = text("creator");
            Item {
                id: node.attribute("id").unwrap_or_default().to_string(),
                title: text("title"),
                artist: if artist.is_empty() {
                    text("albumArtist")
                } else {
                    artist
                },
                album: text("album"),
                art: Some(text("albumArtURI")).filter(|a| !a.is_empty()),
                uri: res.and_then(|r| r.text()).unwrap_or_default().to_string(),
                metadata: text("resMD"),
                description: {
                    let stream = text("streamContent");
                    if stream.is_empty() {
                        text("description")
                    } else {
                        stream
                    }
                },
                duration: res.and_then(|r| r.attribute("duration")).and_then(clock),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_refusal_gives_its_code() {
        let body = "<s:Envelope><s:Body><s:Fault><faultcode>s:Client</faultcode>\
                    <detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\">\
                    <errorCode>711</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>";
        assert_eq!(fault(body), Some(711));
        assert_eq!(fault("<html>Internal error</html>"), None);
        let refused = "Next sur 192.0.2.21 : refusé par Sonos (code 711)";
        assert_eq!(refusal(refused), Some(711));
        assert_eq!(refusal("Next sur 192.0.2.21 : timeout: global"), None);
    }

    #[test]
    fn a_player_gets_time_for_its_slow_actions() {
        for action in [
            "SetAVTransportURI",
            "AddURIToQueue",
            "Play",
            "DelegateGroupCoordinationTo",
        ] {
            assert_eq!(patience(action), Duration::from_secs(12), "{action}");
        }
        for action in ["GetTransportInfo", "SetVolume", "Pause"] {
            assert_eq!(patience(action), Duration::from_millis(2500), "{action}");
        }
    }
    use super::*;

    #[test]
    fn helpers_read_and_write_soap_values() {
        let xml = "<r><CurrentVolume>42</CurrentVolume><Bad>x</Bad></r>";
        assert_eq!(num::<u8>(xml, "CurrentVolume"), 42);
        assert_eq!(num::<i32>(xml, "Bad"), 0);
        assert_eq!(num::<u32>(xml, "Missing"), 0);
        assert_eq!((flag(true), flag(false)), ("1", "0"));
        assert_eq!(escape("a&<b>\"c\""), "a&amp;&lt;b&gt;&quot;c&quot;");
    }

    #[test]
    fn clock_reads_hours_and_radio() {
        assert_eq!(clock("0:03:59"), Some(239));
        assert_eq!(clock("1:00:00"), Some(3600));
        assert_eq!(clock("NOT_IMPLEMENTED"), None);
        assert_eq!(clock("99999999:00:00"), None);
    }

    #[test]
    fn topology_hides_paired_and_satellite_players() {
        let xml = r#"<ZoneGroupState><ZoneGroups>
          <ZoneGroup Coordinator="RINCON_B" ID="RINCON_B:1">
            <ZoneGroupMember UUID="RINCON_A" Location="http://10.0.0.2:1400/x.xml" ZoneName="Bureau" ChannelMapSet="RINCON_A:LF,LF;RINCON_C:RF,RF"/>
            <ZoneGroupMember UUID="RINCON_C" Location="http://10.0.0.3:1400/x.xml" ZoneName="Bureau" Invisible="1"/>
            <ZoneGroupMember UUID="RINCON_B" Location="http://10.0.0.4:1400/x.xml" ZoneName="Salon" HTSatChanMapSet="RINCON_B:LF,RF;RINCON_D:SW">
              <Satellite UUID="RINCON_D" Location="http://10.0.0.6:1400/x.xml" ZoneName="Salon" Invisible="1"/>
            </ZoneGroupMember>
          </ZoneGroup>
          <ZoneGroup Coordinator="RINCON_S" ID="RINCON_S:2">
            <ZoneGroupMember UUID="RINCON_S" Location="http://10.0.0.5:1400/x.xml" ZoneName="Sub" Invisible="1"/>
          </ZoneGroup>
        </ZoneGroups></ZoneGroupState>"#;
        let groups = parse_topology(xml).unwrap();
        assert_eq!(groups.len(), 1);
        let names: Vec<_> = groups[0].members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Salon", "Bureau"]);
        assert_eq!(groups[0].members[1].speakers, 2);
        assert_eq!(groups[0].members[1].ip, "10.0.0.2");
        // The players behind each room: the pair's two, the bar and its sub.
        assert_eq!(groups[0].members[1].players, ["10.0.0.2", "10.0.0.3"]);
        assert_eq!(groups[0].members[0].players, ["10.0.0.4", "10.0.0.6"]);
        // A stereo pair has no sub; the bar has one, and no rear speakers.
        assert!(!groups[0].members[1].sub);
        assert!(groups[0].members[0].sub);
        assert!(!groups[0].members[0].surrounds);
    }

    #[test]
    fn a_room_has_the_satellites_its_channel_map_names() {
        let home_theatre = "RINCON_B:LF,RF;RINCON_D:SW;RINCON_E:LR;RINCON_F:RR";
        assert!(plays(home_theatre, "SW"));
        assert!(plays(home_theatre, "LR"));
        let pair = "RINCON_A:LF,LF;RINCON_C:RF,RF";
        assert!(!plays(pair, "SW"));
        assert!(!plays(pair, "LR"));
        assert!(plays("RINCON_A:LF,LF;RINCON_C:RF,RF;RINCON_S:SW,SW", "SW"));
        assert!(!plays("", "SW"));
    }

    #[test]
    fn a_portable_player_tells_its_battery() {
        assert_eq!(
            parse_battery("RawBattPct:100,BattPct:87,BattChg:NOT_CHARGING,BattTmp:22"),
            Some(Battery {
                level: 87,
                charging: false
            })
        );
        assert!(parse_battery("BattPct:100,BattChg:CHARGING").is_some_and(|b| b.charging));
        // A fixed speaker says only where it belongs.
        assert_eq!(parse_battery("TargetRoomName:Salon"), None);
        assert_eq!(parse_battery(""), None);
    }

    #[test]
    fn a_player_names_its_model() {
        let short = "<root><device><modelName>Sonos Era 100</modelName><displayName>Era 100</displayName></device></root>";
        assert_eq!(parse_model(short).as_deref(), Some("Era 100"));
        let long = "<root><device><modelName>Sonos Play:5</modelName></device></root>";
        assert_eq!(parse_model(long).as_deref(), Some("Play:5"));
        assert_eq!(parse_model("<root/>"), None);
    }

    #[test]
    fn an_addition_tells_what_the_queue_held_before() {
        // In shuffle, a player adds after the track playing (here the
        // second of four), not at the end.
        let xml = "<u:AddURIToQueueResponse xmlns:u=\"urn:schemas-upnp-org:service:AVTransport:1\"><FirstTrackNumberEnqueued>3</FirstTrackNumberEnqueued><NumTracksAdded>184</NumTracksAdded><NewQueueLength>188</NewQueueLength></u:AddURIToQueueResponse>";
        let added = Added {
            first: 3,
            count: 184,
            before: 4,
        };
        assert_eq!(parse_added(xml), added);
    }

    #[test]
    fn didl_reads_queue_items() {
        let xml = r#"<DIDL-Lite xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/" xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/"><item id="Q:0/1"><res duration="0:03:59">x-sonos-http:a.flac</res><upnp:albumArtURI>/getaa?s=1</upnp:albumArtURI><dc:title>Particles</dc:title><dc:creator>Ólafur Arnalds</dc:creator><upnp:album>Island Songs</upnp:album></item></DIDL-Lite>"#;
        let items = parse_didl(xml);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Particles");
        assert_eq!(items[0].artist, "Ólafur Arnalds");
        assert_eq!(items[0].duration, Some(239));
        assert_eq!(items[0].art.as_deref(), Some("/getaa?s=1"));
    }
}

/// Against the real house, on one idle room, muted throughout, putting
/// everything back afterwards: `ONDES_LIVE_ROOM="SdB Étage" cargo test
/// live -- --ignored --nocapture`.
#[cfg(test)]
mod live {
    use super::*;

    #[test]
    #[ignore = "needs speakers on the network"]
    fn live_favorite_of_what_a_room_plays() {
        // Keeps what a room plays as a favourite, finds it among the
        // favourites, then lets it go.
        let name = std::env::var("ONDES_LIVE_ROOM").expect("ONDES_LIVE_ROOM");
        let client = Client::new();
        let seed = discover(Duration::from_secs(5)).unwrap();
        let groups = client.topology(&seed).unwrap();
        let room = groups
            .iter()
            .flat_map(|g| &g.members)
            .find(|m| m.name == name)
            .cloned()
            .expect("the room exists");
        let position = client.position(&room.ip).unwrap();
        let address = if crate::catalog::service_id(&position.res).is_some() {
            position.res.clone()
        } else {
            position.uri.clone()
        };
        let before = client.browse(&seed, "FV:2", 500).unwrap();
        let accounts = crate::catalog::accounts(&before);
        let item = crate::catalog::to_keep(
            &address,
            "Ondes test",
            &position.artist,
            position.art.as_deref(),
            &accounts,
        );
        client
            .add_favorite(&seed, &crate::catalog::favorite(&item))
            .unwrap();
        let after = client.browse(&seed, "FV:2", 500).unwrap();
        let kept = after
            .iter()
            .find(|f| f.title == "Ondes test" && crate::catalog::same_place(&f.uri, &address))
            .cloned();
        if let Some(kept) = &kept {
            println!("kept {} as {}", kept.id, kept.uri);
            client.remove_favorite(&seed, &kept.id).unwrap();
        }
        assert!(kept.is_some(), "the favourite is listed");
        let last = client.browse(&seed, "FV:2", 500).unwrap();
        assert_eq!(last.len(), before.len());
    }

    #[test]
    #[ignore = "needs speakers on the network"]
    fn live_favorite_of_an_album_and_a_playlist() {
        // An album and a playlist as a search finds them, kept as
        // favourites, found again, then let go.
        use crate::smapi::{Entry, Kind};
        let client = Client::new();
        let seed = discover(Duration::from_secs(5)).unwrap();
        let before = client.browse(&seed, "FV:2", 500).unwrap();
        let accounts = crate::catalog::accounts(&before);
        let found = [
            (31, Kind::Album, "album:0634904077969", "Qobuz"),
            (
                9,
                Kind::Playlist,
                "spotify:playlist:37i9dQZF1DZ06evO2VxlyE",
                "Spotify",
            ),
        ];
        for (service, kind, id, name) in found {
            let entry = Entry {
                id: id.into(),
                title: "Ondes test".into(),
                kind,
                can_play: true,
                container: true,
                ..Entry::default()
            };
            let account = crate::catalog::account_for(&accounts, service);
            let mut item = crate::catalog::from_entry(&entry, service, &account).unwrap();
            item.description = name.into();
            client
                .add_favorite(&seed, &crate::catalog::favorite(&item))
                .unwrap();
            let after = client.browse(&seed, "FV:2", 500).unwrap();
            let kept = after
                .iter()
                .find(|f| f.title == "Ondes test" && crate::catalog::same_place(&f.uri, &item.uri))
                .cloned();
            if let Some(kept) = &kept {
                println!("kept {} as {}", kept.id, kept.uri);
                client.remove_favorite(&seed, &kept.id).unwrap();
            }
            assert!(kept.is_some(), "the {name} favourite is listed");
        }
        let last = client.browse(&seed, "FV:2", 500).unwrap();
        assert_eq!(last.len(), before.len());
    }

    #[test]
    #[ignore = "needs speakers on the network"]
    fn live_round_trip_on_an_idle_room() {
        let name = std::env::var("ONDES_LIVE_ROOM").expect("ONDES_LIVE_ROOM");
        let client = Client::new();
        let seed = discover(Duration::from_secs(5)).unwrap();
        let groups = client.topology(&seed).unwrap();
        let room = groups
            .iter()
            .flat_map(|g| &g.members)
            .find(|m| m.name == name)
            .cloned()
            .expect("the room exists");
        assert_ne!(
            client.transport_state(&room.ip).unwrap(),
            "PLAYING",
            "pick an idle room"
        );
        let volume = client.volume(&room.ip).unwrap();
        let mute = client.mute(&room.ip).unwrap();

        client.set_mute(&room.ip, true).unwrap();
        client
            .set_volume(&room.ip, volume.saturating_sub(1))
            .unwrap();
        assert_eq!(client.volume(&room.ip).unwrap(), volume.saturating_sub(1));
        client.set_volume(&room.ip, volume).unwrap();

        // A radio favourite plays straight away.
        let favorites = client.browse(&seed, "FV:2", 100).unwrap();
        let radio = favorites
            .iter()
            .find(|f| f.uri.contains("stream") || f.uri.contains("radio"))
            .expect("a radio favourite");
        client
            .set_uri(&room.ip, &radio.uri, &radio.metadata)
            .unwrap();
        client.transport(&room.ip, "Play").unwrap();
        std::thread::sleep(Duration::from_secs(4));
        let state = client.transport_state(&room.ip).unwrap();
        let media = client.media(&room.ip).unwrap();
        println!("radio: {state}, {}", media.title);
        assert!(matches!(state.as_str(), "PLAYING" | "TRANSITIONING"));
        client.transport(&room.ip, "Stop").unwrap();

        // A playlist favourite goes through the queue.
        if let Some(list) = favorites
            .iter()
            .find(|f| f.uri.starts_with("x-rincon-cpcontainer:"))
        {
            client.clear_queue(&room.ip).unwrap();
            client
                .enqueue(&room.ip, &list.uri, &list.metadata, None)
                .unwrap();
            let queue = client.browse(&room.ip, "Q:0", 5).unwrap();
            println!(
                "{}: {} tracks queued, first {:?}",
                list.title,
                queue.len(),
                queue.first().map(|q| &q.title)
            );
            assert!(!queue.is_empty());
            client.clear_queue(&room.ip).unwrap();
        }

        // Join another idle group and leave it again.
        if let Some(other) = groups.iter().find(|g| {
            g.members.iter().all(|m| m.uuid != room.uuid)
                && client.transport_state(&g.members[0].ip).as_deref() != Ok("PLAYING")
        }) {
            client.join(&room.ip, &other.members[0].uuid).unwrap();
            std::thread::sleep(Duration::from_secs(2));
            let joined = client.topology(&seed).unwrap();
            let together = joined.iter().any(|g| {
                g.members.iter().any(|m| m.uuid == room.uuid)
                    && g.members.iter().any(|m| m.uuid == other.members[0].uuid)
            });
            client.leave(&room.ip).unwrap();
            println!("joined {}: {together}", other.members[0].name);
            assert!(together);
        }

        client.set_mute(&room.ip, mute).unwrap();
        assert_eq!(client.volume(&room.ip).unwrap(), volume);
    }
}
