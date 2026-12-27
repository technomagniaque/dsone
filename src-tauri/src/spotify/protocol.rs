//! Messages of Soloist's local WebSocket, reduced to what dsone shows.
//!
//! Unknown events and fields are ignored: Soloist updates itself on its own
//! schedule (each build expires after 90 days), dsone does not.

use serde::Serialize;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Idle,
    Playing,
    Paused,
    Buffering,
}

impl Status {
    fn parse(v: &Value) -> Option<Self> {
        match v.as_str()? {
            "idle" => Some(Self::Idle),
            "playing" => Some(Self::Playing),
            "paused" => Some(Self::Paused),
            "buffering" => Some(Self::Buffering),
            _ => None,
        }
    }

    /// Audio is flowing, or about to.
    pub fn is_running(self) -> bool {
        matches!(self, Self::Playing | Self::Buffering)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Named {
    pub uri: String,
    pub name: String,
}

/// A track or an episode.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub uri: String,
    pub kind: String,
    pub name: String,
    pub artists: Vec<Named>,
    pub album: Option<Named>,
    pub cover: Option<String>,
    pub duration_ms: u64,
    pub explicit: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub position_ms: u64,
    /// Wall clock (Unix, ms) at which `position_ms` was true.
    pub timestamp_ms: u64,
    pub speed: f64,
}

impl Position {
    pub fn at(&self, now_ms: u64) -> u64 {
        let since = now_ms.saturating_sub(self.timestamp_ms) as f64;
        self.position_ms + (since * self.speed.max(0.0)) as u64
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Quality {
    /// `lossless`, `very_high`, `high`, `normal`, `low` or `unknown`.
    pub tier: String,
    pub bit_depth: Option<u32>,
}

/// What Soloist says it is doing.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Playback {
    pub logged_in: bool,
    /// Soloist is the device Spotify plays to.
    pub is_active: bool,
    pub status: Status,
    pub item: Option<Item>,
    pub context: Option<Named>,
    pub position: Position,
    pub quality: Quality,
    pub volume: Option<u8>,
    pub shuffle: bool,
    pub repeat: String,
    pub upcoming: Vec<Item>,
}

/// What an event changed, beyond the state itself.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// The status was reported (even if it is the same).
    pub status: Option<Status>,
    pub track: bool,
    /// Volume asked for from the Spotify app.
    pub volume: Option<u8>,
    pub error: Option<String>,
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn named(entity: &Value) -> Option<Named> {
    let n = Named {
        uri: text(&entity["uri"]),
        name: text(&entity["decorations"]["identity"]["name"]),
    };
    (!n.uri.is_empty() || !n.name.is_empty()).then_some(n)
}

fn item(entity: &Value) -> Option<Item> {
    let uri = text(&entity["uri"]);
    if uri.is_empty() {
        return None;
    }
    let d = &entity["decorations"];
    let covers = d["visual_identity"]["cover"].as_array();
    // "large" is 640 px: enough for the player, a third of the weight of "xlarge".
    let cover = covers.and_then(|c| {
        ["large", "default", "xlarge", "small"]
            .iter()
            .find_map(|size| c.iter().find(|i| i["size"] == **size))
            .or_else(|| c.first())
            .and_then(|i| i["url"].as_str())
            .filter(|u| u.starts_with("https://"))
            .map(str::to_string)
    });
    Some(Item {
        uri,
        kind: text(&entity["entity_type"]),
        name: text(&d["identity"]["name"]),
        artists: d["creators"]
            .as_array()
            .map(|a| a.iter().filter_map(|c| named(&c["entity"])).collect())
            .unwrap_or_default(),
        album: named(&d["parent"]["entity"]),
        cover,
        duration_ms: d["playback"]["duration_ms"].as_u64().unwrap_or(0),
        explicit: d["playback"]["content_ratings"]
            .as_array()
            .is_some_and(|r| r.iter().any(|x| x == "explicit")),
    })
}

impl Playback {
    fn set_item(&mut self, v: &Value) -> bool {
        let next = item(v);
        let changed = next.as_ref().map(|i| &i.uri) != self.item.as_ref().map(|i| &i.uri);
        self.item = next;
        if changed {
            // The level seldom changes between tracks; the bit depth does.
            self.quality.bit_depth = None;
        }
        changed
    }

    /// Soloist reports the quality in its full state only, sometimes before it
    /// knows the bit depth.
    pub fn lacks_quality(&self) -> bool {
        self.status.is_running()
            && self.item.is_some()
            && match self.quality.tier.as_str() {
                "unknown" => true,
                "lossless" => self.quality.bit_depth.is_none(),
                _ => false,
            }
    }

    fn set_position(&mut self, v: &Value) {
        if let Some(p) = v["position_ms"].as_u64() {
            self.position = Position {
                position_ms: p,
                timestamp_ms: v["timestamp_ms"].as_u64().unwrap_or(0),
                speed: v["speed"].as_f64().unwrap_or(0.0),
            };
        }
    }

    fn set_options(&mut self, v: &Value) {
        if let Some(s) = v["shuffle"].as_bool() {
            self.shuffle = s;
        }
        if let Some(r) = v["repeat"].as_str() {
            self.repeat = r.to_string();
        }
    }

    fn set_volume(&mut self, v: &Value) -> Option<u8> {
        let volume = v.as_u64().map(|n| n.min(100) as u8)?;
        (self.volume.replace(volume) != Some(volume)).then_some(volume)
    }

    fn set_status(&mut self, v: &Value) -> Option<Status> {
        let status = Status::parse(v)?;
        self.status = status;
        Some(status)
    }

    /// Applies one server message.
    pub fn apply(&mut self, message: &str) -> Change {
        let mut change = Change::default();
        let Ok(v) = serde_json::from_str::<Value>(message) else {
            return change;
        };
        match v["type"].as_str().unwrap_or_default() {
            "auth_state" => {
                self.logged_in = v["logged_in"].as_bool().unwrap_or(false);
                self.is_active = v["is_active"].as_bool().unwrap_or(false);
                if !self.logged_in {
                    let logged_out = Playback {
                        volume: self.volume,
                        ..Default::default()
                    };
                    change.track = self.item.is_some();
                    *self = logged_out;
                    change.status = Some(Status::Idle);
                }
            }
            "playback_state" => {
                self.logged_in = true;
                self.is_active = v["is_active"].as_bool().unwrap_or(self.is_active);
                change.track = self.set_item(&v["item"]);
                self.context = named(&v["context"]);
                self.set_position(&v["position"]);
                self.set_options(&v["options"]);
                self.quality = Quality {
                    tier: v["audio_quality"]["tier"]
                        .as_str()
                        .unwrap_or("unknown")
                        .to_string(),
                    bit_depth: v["audio_quality"]["source_bit_depth"]
                        .as_u64()
                        .map(|b| b as u32),
                };
                change.volume = self.set_volume(&v["volume"]);
                change.status = self.set_status(&v["status"]);
            }
            "track_changed" => change.track = self.set_item(&v["item"]),
            "playback_changed" => change.status = self.set_status(&v["status"]),
            "volume_changed" => change.volume = self.set_volume(&v["volume"]),
            "device_changed" => {
                self.is_active = v["is_active"].as_bool().unwrap_or(false);
                if !self.is_active {
                    // Playback moved to another Spotify device.
                    self.status = Status::Idle;
                    change.status = Some(Status::Idle);
                }
            }
            "context_changed" => self.context = named(&v["context"]),
            "options_changed" => self.set_options(&v["options"]),
            "position_sync" => self.set_position(&v["position"]),
            "queue_changed" => {
                self.upcoming = v["upcoming"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|e| item(&e["item"])).collect())
                    .unwrap_or_default();
            }
            "error" => change.error = Some(text(&v["message"])),
            _ => {}
        }
        change
    }
}

/// A command frame. `fields` must be an object.
pub fn command(name: &str, fields: Value) -> String {
    let mut m = json!({ "type": "command", "command": name });
    if let (Some(m), Value::Object(f)) = (m.as_object_mut(), fields) {
        m.extend(f);
    }
    m.to_string()
}

/// `spotify:track:…` from a URI or a shared link; `None` for anything else.
/// Only the kinds Soloist can start.
pub fn playable_uri(input: &str) -> Option<String> {
    let input = input.trim();
    let (kind, id) = if let Some(rest) = input.strip_prefix("spotify:") {
        rest.split_once(':')?
    } else {
        let rest = input
            .strip_prefix("https://")
            .or_else(|| input.strip_prefix("http://"))?
            .strip_prefix("open.spotify.com/")?;
        let path = rest.split(['?', '#']).next()?.trim_end_matches('/');
        // Shared links carry a language: /intl-fr/track/…
        let path = match path.split_once('/') {
            Some((first, tail)) if first.starts_with("intl-") => tail,
            _ => path,
        };
        path.split_once('/')?
    };
    let known = matches!(
        kind,
        "track" | "album" | "playlist" | "artist" | "episode" | "show"
    );
    let valid = id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric());
    (known && valid).then(|| format!("spotify:{kind}:{id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACK: &str = "2JRo0gjbX4GrCqBYdRohoo";

    fn entity() -> Value {
        json!({
            "uri": format!("spotify:track:{TRACK}"),
            "entity_type": "track",
            "decorations": {
                "identity": { "name": "My Song" },
                "visual_identity": { "cover": [
                    { "url": "https://i.scdn.co/image/small", "size": "small" },
                    { "url": "https://i.scdn.co/image/large", "size": "large" }
                ]},
                "parent": { "entity": {
                    "uri": "spotify:album:4aawyAB9vmqN3uQ7FjRGTy",
                    "decorations": { "identity": { "name": "Album" } }
                }},
                "creators": [
                    { "entity": { "uri": "spotify:artist:1", "decorations": { "identity": { "name": "A" } } } },
                    { "entity": { "decorations": { "identity": { "name": "B" } } } }
                ],
                "playback": { "duration_ms": 210000, "content_ratings": ["explicit"] }
            }
        })
    }

    fn state(status: &str) -> String {
        json!({
            "type": "playback_state", "status": status, "is_active": true,
            "audio_quality": { "tier": "lossless", "source_bit_depth": 24 },
            "item": entity(),
            "context": { "uri": "spotify:playlist:x", "decorations": { "identity": { "name": "Mix" } } },
            "position": { "position_ms": 45000, "timestamp_ms": 1000, "speed": 1.0 },
            "volume": 65,
            "options": { "shuffle": true, "repeat": "context" }
        })
        .to_string()
    }

    #[test]
    fn a_full_snapshot_fills_everything() {
        let mut p = Playback::default();
        let c = p.apply(&state("playing"));
        assert_eq!(c.status, Some(Status::Playing));
        assert_eq!(c.volume, Some(65));
        assert!(c.track);
        let i = p.item.clone().unwrap();
        assert_eq!(i.name, "My Song");
        assert_eq!(i.cover.as_deref(), Some("https://i.scdn.co/image/large"));
        assert_eq!(i.artists.len(), 2);
        assert_eq!(i.album.unwrap().name, "Album");
        assert!(i.explicit);
        assert_eq!(
            (p.quality.tier.as_str(), p.quality.bit_depth),
            ("lossless", Some(24))
        );
        assert!(p.shuffle && p.repeat == "context");
        // The same snapshot again changes neither the track nor the volume.
        let c = p.apply(&state("playing"));
        assert!(!c.track);
        assert_eq!(c.volume, None);
    }

    #[test]
    fn a_new_track_does_not_keep_the_bit_depth_of_the_last_one() {
        let mut p = Playback::default();
        assert!(!p.lacks_quality());
        p.apply(&state("playing"));
        assert!(!p.lacks_quality());
        let mut next = entity();
        next["uri"] = json!("spotify:track:another");
        p.apply(&json!({"type": "track_changed", "item": next}).to_string());
        assert_eq!(
            (p.quality.tier.as_str(), p.quality.bit_depth),
            ("lossless", None)
        );
        assert!(p.lacks_quality());
        let mut s: Value = serde_json::from_str(&state("playing")).unwrap();
        s["item"] = next;
        s["audio_quality"]["source_bit_depth"] = json!(16);
        p.apply(&s.to_string());
        assert_eq!(p.quality.bit_depth, Some(16));
        assert!(!p.lacks_quality());
    }

    #[test]
    fn the_position_moves_only_while_playing() {
        let mut p = Playback::default();
        p.apply(&state("playing"));
        assert_eq!(p.position.at(3_000), 47_000);
        p.apply(r#"{"type":"position_sync","position":{"position_ms":5000,"timestamp_ms":3000,"speed":0.0}}"#);
        assert_eq!(p.position.at(9_000), 5_000);
        // A clock that went back must not underflow.
        assert_eq!(p.position.at(0), 5_000);
    }

    #[test]
    fn moving_to_another_device_or_logging_out_stops_here() {
        let mut p = Playback::default();
        p.apply(&state("playing"));
        let c = p.apply(r#"{"type":"device_changed","is_active":false}"#);
        assert_eq!(c.status, Some(Status::Idle));
        p.apply(&state("playing"));
        let c = p.apply(r#"{"type":"auth_state","logged_in":false,"is_active":false}"#);
        assert_eq!(c.status, Some(Status::Idle));
        assert!(p.item.is_none() && !p.logged_in);
    }

    #[test]
    fn unknown_or_broken_messages_change_nothing() {
        let mut p = Playback::default();
        p.apply(&state("paused"));
        let before = p.clone();
        for m in [
            "",
            "not json",
            "[]",
            r#"{"type":"something_new","status":"playing"}"#,
            r#"{"type":"playback_changed","status":"levitating"}"#,
            r#"{"type":"position_sync"}"#,
            r#"{"type":"volume_changed","volume":"loud"}"#,
        ] {
            assert_eq!(p.apply(m), Change::default(), "{m}");
        }
        assert_eq!(p, before);
    }

    #[test]
    fn an_empty_item_is_no_item() {
        let mut p = Playback::default();
        p.apply(r#"{"type":"playback_state","status":"idle","item":{"uri":"","entity_type":""}}"#);
        assert!(p.item.is_none());
        assert_eq!(p.quality.tier, "unknown");
    }

    #[test]
    fn a_cover_that_is_not_https_is_refused() {
        let mut e = entity();
        e["decorations"]["visual_identity"]["cover"] =
            json!([{ "url": "file:///etc/passwd", "size": "large" }]);
        assert_eq!(item(&e).unwrap().cover, None);
    }

    #[test]
    fn errors_are_passed_on() {
        let c = Playback::default().apply(r#"{"type":"error","message":"nope"}"#);
        assert_eq!(c.error.as_deref(), Some("nope"));
    }

    #[test]
    fn commands_have_the_documented_shape() {
        let v: Value =
            serde_json::from_str(&command("seek", json!({"position_ms": 30000}))).unwrap();
        assert_eq!(
            v,
            json!({"type":"command","command":"seek","position_ms":30000})
        );
    }

    #[test]
    fn links_and_uris_become_uris() {
        let want = Some(format!("spotify:track:{TRACK}"));
        for i in [
            format!("spotify:track:{TRACK}"),
            format!(" https://open.spotify.com/track/{TRACK}?si=abc "),
            format!("https://open.spotify.com/intl-fr/track/{TRACK}"),
            format!("https://open.spotify.com/track/{TRACK}/"),
        ] {
            assert_eq!(playable_uri(&i), want, "{i}");
        }
    }

    #[test]
    fn anything_else_is_refused() {
        for i in [
            "",
            "spotify:",
            "spotify:track:",
            "spotify:track:short",
            "spotify:user:2JRo0gjbX4GrCqBYdRohoo",
            "https://evil.example/open.spotify.com/track/2JRo0gjbX4GrCqBYdRohoo",
            "https://open.spotify.com.evil.example/track/2JRo0gjbX4GrCqBYdRohoo",
            "https://open.spotify.com/track/2JRo0gjbX4GrCqBYdRoho\"",
            "https://tidal.com/track/1234567890123456789012",
        ] {
            assert_eq!(playable_uri(i), None, "{i}");
        }
    }
}
