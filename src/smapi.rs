//! The Sonos Music API (SMAPI): the SOAP API each music service runs for
//! Sonos players. Ondes calls it as the Sonos app does, to browse and
//! search a service: anonymously, or with a token the account's owner
//! grants in their browser. Only the library's threads call these.

use std::time::Duration;

use crate::i18n::{Lang, l, lang};
use crate::sonos::{child, content, escape};

const NS: &str = "http://www.sonos.com/Services/1.1";

pub type Result<T> = std::result::Result<T, String>;

/// How a service lets a player in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Auth {
    Anonymous,
    /// The owner signs in on a web page; the service then hands a token.
    AppLink,
    DeviceLink,
    Other,
}

/// A music service as the players list it.
#[derive(Clone, Debug, PartialEq)]
pub struct Service {
    pub id: u32,
    pub name: String,
    pub uri: String,
    pub auth: Auth,
    /// Where its presentation map lives, which lists its searches.
    pub manifest: Option<String>,
}

/// The players' list of services, from `ListAvailableServices`.
pub fn parse_services(xml: &str) -> Vec<Service> {
    let Ok(document) = roxmltree::Document::parse(xml) else {
        return Vec::new();
    };
    document
        .descendants()
        .filter(|n| n.tag_name().name() == "Service")
        .filter_map(|node| {
            let auth = match child(node, "Policy").and_then(|p| p.attribute("Auth")) {
                Some("Anonymous") => Auth::Anonymous,
                Some("AppLink") => Auth::AppLink,
                Some("DeviceLink") => Auth::DeviceLink,
                _ => Auth::Other,
            };
            Some(Service {
                id: node.attribute("Id")?.parse().ok()?,
                name: node.attribute("Name")?.to_string(),
                uri: node
                    .attribute("SecureUri")
                    .or_else(|| node.attribute("Uri"))?
                    .to_string(),
                auth,
                manifest: child(node, "Manifest")
                    .and_then(|m| m.attribute("Uri"))
                    .filter(|u| !u.is_empty())
                    .map(str::to_string),
            })
        })
        .collect()
}

/// What an entry of a service is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Track,
    Album,
    Artist,
    Playlist,
    Stream,
    Podcast,
    /// A show of a radio, or a radio made from an artist: browsed only.
    Program,
    #[default]
    Folder,
}

impl Kind {
    /// The search categories Ondes asks for, in the order it shows them.
    pub const SEARCHED: [Kind; 6] = [
        Kind::Track,
        Kind::Album,
        Kind::Artist,
        Kind::Playlist,
        Kind::Stream,
        Kind::Podcast,
    ];

    pub fn plural(self) -> &'static str {
        match self {
            Kind::Track => l("Titres", "Tracks"),
            Kind::Album => l("Albums", "Albums"),
            Kind::Artist => l("Artistes", "Artists"),
            Kind::Playlist => l("Playlists", "Playlists"),
            Kind::Stream => l("Radios", "Radio"),
            Kind::Podcast => l("Podcasts", "Podcasts"),
            Kind::Program => l("Émissions", "Shows"),
            Kind::Folder => l("Dossiers", "Folders"),
        }
    }

    /// A presentation map's search category, by its standard id.
    fn from_category(id: &str) -> Option<Self> {
        Some(match id {
            "tracks" => Kind::Track,
            "albums" => Kind::Album,
            "artists" => Kind::Artist,
            "playlists" => Kind::Playlist,
            "stations" => Kind::Stream,
            "podcasts" => Kind::Podcast,
            _ => return None,
        })
    }
}

/// One entry of a service: a track, a station, an album, a folder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub id: String,
    pub title: String,
    /// The artist, or the podcast an episode belongs to.
    pub subtitle: String,
    pub album: String,
    pub art: Option<String>,
    pub kind: Kind,
    pub mime: String,
    pub duration: Option<u32>,
    /// Its place on its album.
    pub number: Option<u32>,
    /// A track's artist and album, in the service.
    pub artist_id: Option<String>,
    pub album_id: Option<String>,
    pub can_play: bool,
    /// Whether it opens on more entries.
    pub container: bool,
}

/// A page of entries, and how many there are in all.
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub entries: Vec<Entry>,
    pub total: u32,
}

/// What a service gave Ondes when its owner signed in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub token: String,
    pub key: String,
}

/// The page the owner signs in on, and the code that ties it to Ondes.
#[derive(Clone, Debug)]
pub struct Link {
    pub url: String,
    pub code: String,
    pub device: String,
}

/// Why a call failed, when the answer matters.
#[derive(Debug, PartialEq)]
pub enum Failure {
    /// The owner has not signed in yet.
    NotLinkedYet,
    /// The token no longer works: sign in again.
    SignedOut,
    Other(String),
}

impl From<Failure> for String {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::NotLinkedYet => l(
                "Connexion pas encore validée.",
                "Sign-in not confirmed yet.",
            )
            .into(),
            Failure::SignedOut => l(
                "La connexion au service a expiré.",
                "The service sign-in has expired.",
            )
            .into(),
            Failure::Other(error) => error,
        }
    }
}

/// "Qobuz : reason", with the colon of the language on screen.
fn said(service: &str, what: impl std::fmt::Display) -> String {
    match lang() {
        Lang::Fr => format!("{service} : {what}"),
        Lang::En => format!("{service}: {what}"),
    }
}

/// Calls services for one household, as one of its players.
#[derive(Clone)]
pub struct Caller {
    agent: ureq::Agent,
    household: String,
    device: String,
}

impl Caller {
    pub fn new(household: String, device: String) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(8)))
            // SOAP faults come with a 500; their body says what went wrong.
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            agent,
            household,
            device,
        }
    }

    /// Fetches a page, such as a service's manifest.
    pub fn fetch(&self, url: &str) -> Result<String> {
        self.agent
            .get(url)
            .call()
            .map_err(|e| e.to_string())?
            .body_mut()
            .read_to_string()
            .map_err(|e| e.to_string())
    }

    /// The categories a service searches, from its presentation map.
    pub fn search_categories(&self, manifest: &str) -> Result<Vec<(Kind, String)>> {
        let manifest = self.fetch(manifest)?;
        // The manifest is a small JSON object; the map's address is the
        // first `uri` after `presentationMap`.
        let map = manifest
            .split_once("\"presentationMap\"")
            .and_then(|(_, rest)| rest.split_once("\"uri\""))
            .and_then(|(_, rest)| rest.split('"').nth(1))
            .ok_or(l("pas de carte de présentation", "No presentation map"))?
            .replace("\\/", "/");
        let xml = self.fetch(&map)?;
        let document = roxmltree::Document::parse(&xml).map_err(|e| e.to_string())?;
        let mut categories = Vec::new();
        if let Some(search) = document
            .descendants()
            .find(|n| n.tag_name().name() == "SearchCategories")
        {
            for category in search
                .children()
                .filter(|n| n.tag_name().name() == "Category")
            {
                let (Some(kind), Some(mapped)) = (
                    category.attribute("id").and_then(Kind::from_category),
                    category.attribute("mappedId"),
                ) else {
                    continue;
                };
                if !categories.iter().any(|(k, _)| *k == kind) {
                    categories.push((kind, mapped.to_string()));
                }
            }
        }
        Ok(categories)
    }

    /// One SOAP call. A token the service renews on the way is written
    /// back into `token`, for the caller to keep.
    fn call(
        &self,
        service: &Service,
        token: &mut Option<Token>,
        action: &str,
        body: &str,
    ) -> std::result::Result<String, Failure> {
        for _ in 0..2 {
            let login = token
                .as_ref()
                .map(|t| {
                    format!(
                        "<loginToken><token>{}</token><key>{}</key><householdId>{}</householdId></loginToken>",
                        escape(&t.token),
                        escape(&t.key),
                        escape(&self.household)
                    )
                })
                .unwrap_or_default();
            let envelope = format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
                 <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
                 <s:Header><credentials xmlns=\"{NS}\"><deviceId>{}</deviceId>\
                 <deviceProvider>Sonos</deviceProvider>{login}</credentials></s:Header>\
                 <s:Body><{action} xmlns=\"{NS}\">{body}</{action}></s:Body></s:Envelope>",
                escape(&self.device)
            );
            let xml = self
                .agent
                .post(&service.uri)
                .header("Content-Type", "text/xml; charset=\"utf-8\"")
                .header("SOAPACTION", &format!("\"{NS}#{action}\""))
                .header("Accept-Language", "fr-FR")
                .send(envelope)
                .map_err(|e| Failure::Other(said(&service.name, e)))?
                .body_mut()
                .read_to_string()
                .map_err(|e| Failure::Other(said(&service.name, e)))?;
            let Some(code) = text(&xml, "faultcode") else {
                return Ok(xml);
            };
            if code.ends_with("TokenRefreshRequired") {
                let renewed = token_in(&xml);
                if renewed.is_some() {
                    *token = renewed;
                    continue;
                }
            }
            return Err(classify(&code, &xml, &service.name));
        }
        Err(Failure::SignedOut)
    }

    /// The children of `id`, `root` being the service's top level.
    pub fn browse(
        &self,
        service: &Service,
        token: &mut Option<Token>,
        id: &str,
        count: u32,
    ) -> std::result::Result<Page, Failure> {
        self.page(service, token, "getMetadata", id, None, count)
    }

    pub fn search(
        &self,
        service: &Service,
        token: &mut Option<Token>,
        category: &str,
        term: &str,
        count: u32,
    ) -> std::result::Result<Page, Failure> {
        self.page(service, token, "search", category, Some(term), count)
    }

    /// A page of `id` (a folder, or a search category with its `term`).
    fn page(
        &self,
        service: &Service,
        token: &mut Option<Token>,
        action: &str,
        id: &str,
        term: Option<&str>,
        count: u32,
    ) -> std::result::Result<Page, Failure> {
        let term = term
            .map(|t| format!("<term>{}</term>", escape(t)))
            .unwrap_or_default();
        let body = format!(
            "<id>{}</id>{term}<index>0</index><count>{count}</count>",
            escape(id)
        );
        let xml = self.call(service, token, action, &body)?;
        Ok(parse_page(&xml))
    }

    /// One item, such as the track playing, as a page of one.
    pub fn media(
        &self,
        service: &Service,
        token: &mut Option<Token>,
        id: &str,
    ) -> std::result::Result<Page, Failure> {
        let body = format!("<id>{}</id>", escape(id));
        let xml = self.call(service, token, "getMediaMetadata", &body)?;
        let document =
            roxmltree::Document::parse(&xml).map_err(|e| Failure::Other(said(&service.name, e)))?;
        let entries: Vec<Entry> = document
            .descendants()
            .find(|n| n.tag_name().name() == "getMediaMetadataResult")
            .map(parse_entry)
            .into_iter()
            .collect();
        Ok(Page {
            total: entries.len() as u32,
            entries,
        })
    }

    /// The address of a track's file, as the service hands it to players.
    pub fn media_uri(
        &self,
        service: &Service,
        token: &mut Option<Token>,
        id: &str,
    ) -> std::result::Result<String, Failure> {
        let body = format!("<id>{}</id>", escape(id));
        let xml = self.call(service, token, "getMediaURI", &body)?;
        text(&xml, "getMediaURIResult")
            .ok_or_else(|| Failure::Other(said(&service.name, l("pas d'adresse", "no address"))))
    }

    /// Asks the service for a sign-in page tied to this household.
    pub fn begin_link(&self, service: &Service) -> Result<Link> {
        let household = format!("<householdId>{}</householdId>", escape(&self.household));
        let action = if service.auth == Auth::DeviceLink {
            "getDeviceLinkCode"
        } else {
            "getAppLink"
        };
        let xml = self.call(service, &mut None, action, &household)?;
        Ok(Link {
            url: text(&xml, "regUrl").ok_or(l("pas de page de connexion", "No sign-in page"))?,
            code: text(&xml, "linkCode").ok_or(l("pas de code de connexion", "No sign-in code"))?,
            device: text(&xml, "linkDeviceId").unwrap_or_default(),
        })
    }

    /// The token, once the owner has signed in on the link's page.
    pub fn finish_link(
        &self,
        service: &Service,
        link: &Link,
    ) -> std::result::Result<Token, Failure> {
        let body = format!(
            "<householdId>{}</householdId><linkCode>{}</linkCode><linkDeviceId>{}</linkDeviceId>",
            escape(&self.household),
            escape(&link.code),
            escape(&link.device)
        );
        let xml = self.call(service, &mut None, "getDeviceAuthToken", &body)?;
        token_in(&xml).ok_or_else(|| {
            Failure::Other(
                l(
                    "réponse de connexion incomplète",
                    "Incomplete sign-in response",
                )
                .into(),
            )
        })
    }
}

/// What a fault means for the caller.
fn classify(code: &str, xml: &str, service: &str) -> Failure {
    if code.contains("NOT_LINKED_RETRY") {
        Failure::NotLinkedYet
    } else if [
        "AuthTokenExpired",
        "LoginUnauthorized",
        "LoginUnsupported",
        "TokenRefreshRequired",
    ]
    .iter()
    .any(|c| code.contains(c))
    {
        Failure::SignedOut
    } else {
        let reason = text(xml, "faultstring").unwrap_or_else(|| code.to_string());
        Failure::Other(said(service, reason))
    }
}

/// The token and key a service hands out, in its response.
fn token_in(xml: &str) -> Option<Token> {
    text(xml, "authToken")
        .zip(text(xml, "privateKey"))
        .map(|(token, key)| Token { token, key })
}

/// The text of the first element named `name`, whatever its namespace.
fn text(xml: &str, name: &str) -> Option<String> {
    let document = roxmltree::Document::parse(xml).ok()?;
    content(document.descendants().find(|n| n.tag_name().name() == name))
}

fn parse_page(xml: &str) -> Page {
    let Ok(document) = roxmltree::Document::parse(xml) else {
        return Page::default();
    };
    let entries: Vec<Entry> = document
        .descendants()
        .filter(|n| matches!(n.tag_name().name(), "mediaCollection" | "mediaMetadata"))
        .map(parse_entry)
        .filter(|e| !e.id.is_empty())
        .collect();
    let total = document
        .descendants()
        .find(|n| n.tag_name().name() == "total")
        .and_then(|n| n.text())
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(entries.len() as u32);
    Page { entries, total }
}

fn parse_entry(node: roxmltree::Node) -> Entry {
    let find = |parent: roxmltree::Node, name: &str| content(child(parent, name));
    let nested = |group: &str, name: &str| child(node, group).and_then(|g| find(g, name));
    let container = node.tag_name().name() == "mediaCollection";
    let item_type = find(node, "itemType").unwrap_or_default();
    let semantic = find(node, "semanticType").unwrap_or_default();
    let kind = match item_type.as_str() {
        "track" => Kind::Track,
        "stream" => Kind::Stream,
        "program" => Kind::Program,
        "album" | "audiobook" => Kind::Album,
        "artist" => Kind::Artist,
        "playlist" | "albumList" | "trackList" | "artistTrackList" => Kind::Playlist,
        "show" => Kind::Podcast,
        _ if semantic.contains("podcast") => Kind::Podcast,
        _ => Kind::Folder,
    };
    let can_play = match find(node, "canPlay") {
        Some(value) => value == "true",
        // An item plays unless it says otherwise; a folder does not.
        None => !container || matches!(kind, Kind::Stream),
    } || nested("trackMetadata", "canPlay").as_deref() == Some("true");
    Entry {
        id: find(node, "id").unwrap_or_default(),
        title: find(node, "title").unwrap_or_default(),
        subtitle: nested("trackMetadata", "artist")
            .or_else(|| find(node, "artist"))
            .or_else(|| nested("trackMetadata", "podcast"))
            .unwrap_or_default(),
        album: nested("trackMetadata", "album").unwrap_or_default(),
        art: nested("trackMetadata", "albumArtURI")
            .or_else(|| find(node, "albumArtURI"))
            .or_else(|| nested("streamMetadata", "logo")),
        mime: find(node, "mimeType").unwrap_or_default(),
        duration: nested("trackMetadata", "duration").and_then(|d| d.parse().ok()),
        number: nested("trackMetadata", "trackNumber").and_then(|n| n.parse().ok()),
        artist_id: nested("trackMetadata", "artistId"),
        album_id: nested("trackMetadata", "albumId"),
        // A station listed as a collection still plays as one.
        container: container && !matches!(kind, Kind::Stream),
        kind,
        can_play,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn services_keep_their_sign_in_and_manifest() {
        let xml = r#"<Services><Service Id="31" Name="Qobuz" Version="1.1" Uri="https://q/sonos" SecureUri="https://q/sonos" ContainerType="MService" Capabilities="1"><Policy Auth="AppLink" PollInterval="120"/><Manifest Version="258" Uri="https://m/q"/></Service><Service Id="585" Name="Radio France" Uri="https://rf" SecureUri="https://rf"><Policy Auth="Anonymous"/><Manifest Uri=""/></Service></Services>"#;
        let services = parse_services(xml);
        assert_eq!(services.len(), 2);
        assert_eq!(services[0].auth, Auth::AppLink);
        assert_eq!(services[0].manifest.as_deref(), Some("https://m/q"));
        assert_eq!(services[1].auth, Auth::Anonymous);
        assert_eq!(services[1].manifest, None);
    }

    #[test]
    fn pages_read_stations_folders_and_episodes() {
        let xml = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body xmlns:ns="http://www.sonos.com/Services/1.1"><ns:getMetadataResponse><ns:getMetadataResult><ns:index>0</ns:index><ns:count>3</ns:count><ns:total>42</ns:total>
<ns:mediaCollection><ns:id>station:FIP</ns:id><ns:itemType>stream</ns:itemType><ns:canPlay>true</ns:canPlay><ns:title><![CDATA[FIP]]></ns:title><ns:albumArtURI><![CDATA[https://x/fip.jpg]]></ns:albumArtURI></ns:mediaCollection>
<ns:mediaCollection><ns:id>collection:1</ns:id><ns:itemType>container</ns:itemType><ns:canPlay>false</ns:canPlay><ns:title>Les directs</ns:title></ns:mediaCollection>
<ns:mediaMetadata><ns:id>podcast:a:ep:b</ns:id><ns:itemType>track</ns:itemType><ns:mimeType>audio/mp4</ns:mimeType><ns:title>Episode</ns:title><ns:trackMetadata><ns:duration>3512</ns:duration><ns:podcast>Au cœur du jazz</ns:podcast></ns:trackMetadata></ns:mediaMetadata>
</ns:getMetadataResult></ns:getMetadataResponse></s:Body></s:Envelope>"#;
        let page = parse_page(xml);
        assert_eq!(page.total, 42);
        let [station, folder, episode] = &page.entries[..] else {
            panic!("three entries");
        };
        assert_eq!(station.kind, Kind::Stream);
        assert!(station.can_play && !station.container);
        assert_eq!(station.art.as_deref(), Some("https://x/fip.jpg"));
        assert_eq!(folder.kind, Kind::Folder);
        assert!(folder.container && !folder.can_play);
        assert_eq!(episode.kind, Kind::Track);
        assert_eq!(episode.subtitle, "Au cœur du jazz");
        assert_eq!(episode.duration, Some(3512));
        assert!(episode.can_play);
    }

    #[test]
    fn faults_say_what_to_do() {
        let fault = "<Envelope><Body><Fault><faultcode>Client.SearchFailed</faultcode><faultstring>Bad term</faultstring></Fault></Body></Envelope>";
        assert_eq!(
            classify("Client.NOT_LINKED_RETRY", fault, "Qobuz"),
            Failure::NotLinkedYet
        );
        assert_eq!(
            classify("Client.AuthTokenExpired", fault, "Qobuz"),
            Failure::SignedOut
        );
        assert_eq!(
            classify("Client.SearchFailed", fault, "Qobuz"),
            Failure::Other("Qobuz : Bad term".into())
        );
        assert_eq!(text("<a><b> </b></a>", "b"), None);
    }
}
