//! Web API answers, reduced to what dsone shows.
//!
//! Spotify removes and restores fields several times a year: everything but
//! the URI is optional, and an entry without one is skipped.

use serde::Serialize;
use serde_json::Value;

use crate::spotify::playable_uri;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Ref {
    pub id: String,
    pub name: String,
}

/// A track, episode, album, artist or playlist.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub uri: String,
    pub id: String,
    pub kind: String,
    pub name: String,
    pub artists: Vec<Ref>,
    pub album: Option<Ref>,
    /// Artwork, exactly as Spotify serves it.
    pub cover: Option<String>,
    /// The same thing on open.spotify.com: Spotify asks for this link wherever
    /// its artwork or titles are shown.
    pub link: String,
    pub duration_ms: u64,
    pub explicit: bool,
    /// False for what Spotify will not play here, local files included.
    pub playable: bool,
    /// Playlists: who made it.
    pub owner: Option<String>,
    /// Albums and playlists: number of tracks.
    pub total: Option<u64>,
    pub year: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub items: Vec<Entry>,
    pub total: u64,
    /// Where the next page starts, to be handed back as it is.
    pub next: Option<String>,
}

/// An album or a playlist, with its first tracks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Collection {
    pub entry: Entry,
    /// `None`: Spotify does not share the contents. It still plays.
    pub tracks: Option<Page>,
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn https(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|u| u.starts_with("https://"))
        .map(String::from)
}

fn named(v: &Value) -> Option<Ref> {
    let name = text(&v["name"]);
    (!name.is_empty()).then(|| Ref {
        id: text(&v["id"]),
        name,
    })
}

/// The image closest to a 300 px card without being smaller; Spotify lists the
/// widest first, and gives no size for some playlists.
fn cover(images: &Value) -> Option<String> {
    let images = images.as_array()?;
    images
        .iter()
        .rev()
        .find(|i| i["width"].as_u64().is_some_and(|w| w >= 300))
        .or_else(|| images.first())
        .and_then(|i| https(&i["url"]))
}

pub fn entry(v: &Value) -> Option<Entry> {
    let uri = text(&v["uri"]);
    let mut parts = uri.splitn(3, ':');
    let (Some("spotify"), Some(kind), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    let (kind, id) = (kind.to_string(), id.to_string());
    let local = kind == "local" || v["is_local"].as_bool() == Some(true);
    // `items` since February 2026, `tracks` before.
    let listed = v["items"]["total"]
        .as_u64()
        .or_else(|| v["tracks"]["total"].as_u64());
    Some(Entry {
        kind: if local { "track".into() } else { kind.clone() },
        name: text(&v["name"]),
        artists: v["artists"]
            .as_array()
            .map(|a| a.iter().filter_map(named).collect())
            .unwrap_or_default(),
        album: named(&v["album"]),
        cover: cover(&v["images"]).or_else(|| cover(&v["album"]["images"])),
        link: if local {
            String::new()
        } else {
            format!("https://open.spotify.com/{kind}/{id}")
        },
        duration_ms: v["duration_ms"].as_u64().unwrap_or_default(),
        explicit: v["explicit"].as_bool().unwrap_or_default(),
        playable: !local
            && v["is_playable"].as_bool() != Some(false)
            && playable_uri(&uri).is_some(),
        owner: v["owner"]["display_name"].as_str().map(String::from),
        total: v["total_tracks"].as_u64().or(listed),
        year: v["release_date"]
            .as_str()
            .and_then(|d| d.get(..4))
            .map(String::from),
        uri,
        id,
    })
}

/// `inner`: the key that holds the thing itself in lists that wrap it with a
/// date (`item` in a playlist, `track` or `album` in the library).
pub fn page(v: &Value, inner: Option<&str>) -> Option<Page> {
    let raw = v["items"].as_array()?;
    let items = raw
        .iter()
        .filter_map(|i| entry(inner.map_or(i, |k| &i[k])))
        .collect();
    let next = if v["next"].is_string() {
        match v["cursors"]["after"].as_str() {
            Some(after) => Some(after.to_string()),
            // Counted on what Spotify sent, not on what was kept: skipped
            // entries must not be asked for again.
            None if !raw.is_empty() => {
                Some((v["offset"].as_u64().unwrap_or(0) + raw.len() as u64).to_string())
            }
            None => None,
        }
    } else {
        None
    };
    Some(Page {
        items,
        total: v["total"].as_u64().unwrap_or(raw.len() as u64),
        next,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "2up3OPMp9Tb4dAKM2erWXQ";

    #[test]
    fn a_track_keeps_what_is_shown() {
        let e = entry(&json!({
            "uri": format!("spotify:track:{ID}"), "id": ID, "name": "Song",
            "artists": [{"id": "a", "name": "A"}, {"name": ""}],
            "album": {"id": "b", "name": "B", "images": [
                {"url": "https://i.scdn.co/640", "width": 640},
                {"url": "https://i.scdn.co/300", "width": 300},
                {"url": "https://i.scdn.co/64", "width": 64}]},
            "duration_ms": 1000, "explicit": true
        }))
        .unwrap();
        assert_eq!(e.cover.as_deref(), Some("https://i.scdn.co/300"));
        assert_eq!(e.link, format!("https://open.spotify.com/track/{ID}"));
        assert_eq!(e.artists.len(), 1);
        assert!(e.playable && e.explicit);
    }

    #[test]
    fn local_and_unavailable_tracks_are_shown_but_not_playable() {
        let local = entry(&json!({"uri": "spotify:local:a:b:c:12", "is_local": true})).unwrap();
        assert!(!local.playable && local.link.is_empty());
        assert_eq!(local.kind, "track");
        let gone =
            entry(&json!({"uri": format!("spotify:track:{ID}"), "is_playable": false})).unwrap();
        assert!(!gone.playable);
    }

    #[test]
    fn a_cover_that_is_not_https_is_refused() {
        let e = entry(&json!({"uri": format!("spotify:album:{ID}"),
            "images": [{"url": "file:///etc/passwd", "width": 300}]}));
        assert_eq!(e.unwrap().cover, None);
    }

    #[test]
    fn holes_are_skipped_without_shifting_the_next_page() {
        let p = page(
            &json!({"offset": 10, "total": 40, "next": "https://…", "items": [
                null, {"uri": format!("spotify:playlist:{ID}"), "items": {"total": 7}}, {}]}),
            None,
        )
        .unwrap();
        assert_eq!(p.items.len(), 1);
        assert_eq!(p.items[0].total, Some(7));
        assert_eq!(p.next.as_deref(), Some("13"));
    }

    #[test]
    fn followed_artists_continue_by_cursor() {
        let v = json!({"next": "https://…", "cursors": {"after": "abc"}, "items": []});
        assert_eq!(page(&v, None).unwrap().next.as_deref(), Some("abc"));
    }

    #[test]
    fn an_answer_without_a_list_is_not_a_page() {
        assert_eq!(page(&json!({"items": "no"}), None), None);
    }
}
