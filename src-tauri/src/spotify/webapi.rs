//! Spotify's catalogue and the user's library, through the documented Web API.
//!
//! Optional: Soloist plays without it. The user creates their own app on
//! Spotify's site and gives dsone its Client ID; there is no secret. Tokens are
//! encrypted in `services/spotify/webapi.bin`, and never logged.

mod login;
pub mod model;
#[cfg(test)]
pub(super) mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::soloist::Paths;
use crate::crypto::Crypto;
use crate::proxy_http::ProxiedHttp;
use login::{encode, Login};
use model::{entry, page, Collection, Page};

/// Read the library and playlists; save and follow. Playback is Soloist's, but
/// for one thing it has no command for: starting an album or a playlist at a
/// chosen track.
const SCOPES: &str = "playlist-read-private playlist-read-collaborative user-library-read \
                      user-library-modify user-follow-read user-follow-modify \
                      user-read-playback-state user-modify-playback-state";
const LOGIN_TIME: Duration = Duration::from_secs(300);
const REQUEST_TIME: Duration = Duration::from_secs(20);
/// Longest `Retry-After` worth making the user wait for.
const SHORT_WAIT: u64 = 5;
/// Spotify asks apps not to request the same data over and over.
const CACHE_TIME: Duration = Duration::from_secs(300);
const CACHE_MAX: usize = 200;

/// `{ kind, message }` once serialized, like `SoneError`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("Connect your Spotify library first")]
    NotConnected,
    #[error("Spotify needs your permission again")]
    ConsentNeeded,
    #[error("You did not give permission")]
    Declined,
    #[error("The sign-in was cancelled")]
    Cancelled,
    #[error("Spotify did not answer the sign-in in time")]
    TimedOut,
    /// The Client ID or its settings, not the user's account.
    #[error(
        "Spotify refused this Client ID ({0}). Check it, and its redirect URI, on Spotify's site"
    )]
    BadApp(String),
    #[error("Spotify's request limit for your app is reached. Try again {}", when(*.0))]
    Quota(u64),
    #[error("Too many requests to Spotify. Try again {}", when(*.0))]
    RateLimited(u64),
    #[error("Spotify refused: {0}")]
    Forbidden(String),
    #[error("Spotify does not have this, or does not share it")]
    NotFound,
    #[error("Spotify is having trouble (error {0}). Try again later")]
    Server(u16),
    #[error("Spotify refused the request (error {0})")]
    Refused(u16),
    #[error("Spotify could not be reached: {0}")]
    Network(String),
    #[error("Spotify's answer could not be read")]
    Unreadable,
    #[error("This is not a Spotify item")]
    Invalid,
    #[error("Spotify {0}")]
    Device(&'static str),
    /// Connected before dsone asked for the permission to start playback.
    #[error("Disconnect your Spotify library and connect it again to allow this")]
    Permission,
    #[error("The Spotify connection could not be saved: {0}")]
    Storage(String),
}

fn when(seconds: u64) -> String {
    match seconds {
        0..=90 => format!("in {} seconds", seconds.max(1)),
        91..=5400 => format!("in {} minutes", seconds.div_ceil(60)),
        _ => format!("in {} hours", seconds.div_ceil(3600)),
    }
}

impl Serialize for Error {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let kind = match self {
            Self::NotConnected => "NotConnected",
            Self::ConsentNeeded => "ConsentNeeded",
            Self::Declined => "Declined",
            Self::Cancelled => "Cancelled",
            Self::TimedOut => "TimedOut",
            Self::BadApp(_) => "BadApp",
            Self::Quota(_) => "Quota",
            Self::RateLimited(_) => "RateLimited",
            Self::Forbidden(_) => "Forbidden",
            Self::NotFound => "NotFound",
            Self::Server(_) => "Server",
            Self::Refused(_) => "Refused",
            Self::Network(_) => "Network",
            Self::Unreadable => "Unreadable",
            Self::Invalid => "Invalid",
            Self::Device(_) => "Device",
            Self::Permission => "Permission",
            Self::Storage(_) => "Storage",
        };
        let mut out = s.serialize_struct("Error", 2)?;
        out.serialize_field("kind", kind)?;
        out.serialize_field("message", &self.to_string())?;
        out.end()
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Tokens {
    access: String,
    refresh: String,
    /// Unix time, in seconds.
    expires: u64,
    /// What the user allowed. Empty when an earlier dsone stored it.
    #[serde(default)]
    scope: String,
}

// By hand: a derived one would print the tokens.
impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("expires", &self.expires)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    client_id: String,
    tokens: Option<Tokens>,
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: String,
    expires_in: u64,
    refresh_token: Option<String>,
    scope: Option<String>,
}

/// What the interface shows about the connection.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub connected: bool,
    /// Kept after a disconnection, so it need not be typed again.
    pub client_id: String,
    /// It was connected, and Spotify wants the user's permission again. Happens
    /// at least every six months.
    pub consent_needed: bool,
    pub redirect_uri: String,
}

struct Endpoints {
    accounts: String,
    api: String,
}

#[derive(Default)]
struct Inner {
    saved: Saved,
    consent_needed: bool,
    cache: HashMap<String, (Instant, Value)>,
    /// Changes with the account and with each write: an answer asked for
    /// before is not kept.
    epoch: u64,
    /// Groups of requests Spotify told us to stop, until when, and whether it
    /// is the quota.
    paused: HashMap<String, (Instant, bool)>,
    login: Option<CancellationToken>,
}

pub struct WebApi {
    paths: Paths,
    crypto: Arc<Crypto>,
    http: ProxiedHttp,
    endpoints: Endpoints,
    inner: Mutex<Inner>,
    /// Held while tokens change: Spotify may replace the refresh token at each
    /// use, so two refreshes at once would lose one.
    changing: tokio::sync::Mutex<()>,
}

fn now() -> u64 {
    super::now_ms() / 1000
}

/// reqwest's messages carry the URL; the search is nobody's business in a log.
fn unreachable(e: reqwest::Error) -> Error {
    Error::Network(e.without_url().to_string())
}

fn retry_after(r: &reqwest::Response) -> Option<u64> {
    r.headers().get("retry-after")?.to_str().ok()?.parse().ok()
}

/// Requests Spotify is likely to count together: `search`, `albums`,
/// `me/tracks`… The real groups are not published.
fn group(path: &str) -> String {
    let mut parts = path.trim_start_matches('/').split('/');
    match (parts.next(), parts.next()) {
        (Some("me"), Some(what)) => format!("me/{what}"),
        (first, _) => first.unwrap_or_default().to_string(),
    }
}

/// `offset` or `after`, handed back by the interface.
fn cursor_ok(cursor: &str) -> bool {
    cursor.len() <= 40 && cursor.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn offset(cursor: Option<&str>) -> Result<u32, Error> {
    cursor.map_or(Ok(0), |c| c.parse().map_err(|_| Error::Invalid))
}

fn id_ok(id: &str) -> Result<&str, Error> {
    let ok = id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric());
    ok.then_some(id).ok_or(Error::Invalid)
}

impl WebApi {
    pub fn new(config_dir: &Path, crypto: Arc<Crypto>, http: ProxiedHttp) -> Self {
        Self::with_endpoints(
            config_dir,
            crypto,
            http,
            Endpoints {
                accounts: "https://accounts.spotify.com".into(),
                api: "https://api.spotify.com/v1".into(),
            },
        )
    }

    fn with_endpoints(
        config_dir: &Path,
        crypto: Arc<Crypto>,
        http: ProxiedHttp,
        endpoints: Endpoints,
    ) -> Self {
        let paths = Paths::new(config_dir);
        let saved = std::fs::read(Self::file(&paths))
            .ok()
            .and_then(|d| crypto.decrypt(&d).ok())
            .and_then(|p| serde_json::from_slice(&p).ok())
            .unwrap_or_default();
        Self {
            paths,
            crypto,
            http,
            endpoints,
            inner: Mutex::new(Inner {
                saved,
                ..Inner::default()
            }),
            changing: tokio::sync::Mutex::new(()),
        }
    }

    fn file(paths: &Paths) -> PathBuf {
        paths.root.join("webapi.bin")
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        super::lock(&self.inner)
    }

    pub fn connection(&self) -> Connection {
        let i = self.lock();
        Connection {
            connected: i.saved.tokens.is_some(),
            client_id: i.saved.client_id.clone(),
            consent_needed: i.consent_needed,
            redirect_uri: format!("http://127.0.0.1:{}/callback", login::PORT),
        }
    }

    fn save(&self, saved: &Saved) -> Result<(), Error> {
        let write = || -> Result<(), String> {
            self.paths.prepare().map_err(|e| e.to_string())?;
            let plain = serde_json::to_vec(saved).map_err(|e| e.to_string())?;
            let data = self.crypto.encrypt(&plain).map_err(|e| e.to_string())?;
            let file = Self::file(&self.paths);
            let tmp = file.with_extension("tmp");
            std::fs::write(&tmp, data)
                .and_then(|()| std::fs::rename(&tmp, &file))
                .map_err(|e| e.to_string())
        };
        write().map_err(Error::Storage)
    }

    /// Replaces what is stored and forgets everything read with it.
    fn replace(&self, saved: Saved, consent_needed: bool) -> Result<(), Error> {
        let written = self.save(&saved);
        let mut i = self.lock();
        i.saved = saved;
        i.consent_needed = consent_needed;
        i.cache.clear();
        i.paused.clear();
        i.epoch += 1;
        written
    }

    // ---- Sign-in ----

    /// The whole sign-in: `open` shows Spotify's page in the browser.
    pub async fn connect(
        &self,
        client_id: &str,
        open: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<(), Error> {
        let client_id = client_id.trim();
        if client_id.len() != 32 || !client_id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::BadApp("a Client ID has 32 characters".into()));
        }
        let cancel = CancellationToken::new();
        if let Some(previous) = self.lock().login.replace(cancel.clone()) {
            previous.cancel();
        }
        let sign_in = async {
            let login = Login::new(&self.endpoints.accounts, client_id).await?;
            open(&login.url).map_err(Error::Network)?;
            let code = tokio::time::timeout(LOGIN_TIME, login.code())
                .await
                .map_err(|_| Error::TimedOut)??;
            self.exchange(&login, &code).await
        };
        let tokens = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(Error::Cancelled),
            r = sign_in => r?,
        };
        let _held = self.changing.lock().await;
        // Cancelled or disconnected while waiting for the lock.
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        self.replace(
            Saved {
                client_id: client_id.to_string(),
                tokens: Some(tokens),
            },
            false,
        )
    }

    pub fn cancel_login(&self) {
        if let Some(login) = self.lock().login.take() {
            login.cancel();
        }
    }

    /// Forgets the tokens. Access itself is withdrawn on Spotify's site.
    pub async fn disconnect(&self) -> Result<(), Error> {
        self.cancel_login();
        let _held = self.changing.lock().await;
        let client_id = self.lock().saved.client_id.clone();
        self.replace(
            Saved {
                client_id,
                tokens: None,
            },
            false,
        )
    }

    async fn exchange(&self, login: &Login, code: &str) -> Result<Tokens, Error> {
        let answer = self
            .token_request(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", &login.redirect),
                ("client_id", &login.client_id),
                ("code_verifier", &login.verifier),
            ])
            .await?;
        Ok(Tokens {
            access: answer.access_token,
            refresh: answer.refresh_token.ok_or(Error::Unreadable)?,
            expires: now() + answer.expires_in,
            // Left out when it is what was asked for.
            scope: answer.scope.unwrap_or_else(|| SCOPES.into()),
        })
    }

    async fn token_request(&self, form: &[(&str, &str)]) -> Result<TokenAnswer, Error> {
        let r = self
            .client()?
            .post(format!("{}/api/token", self.endpoints.accounts))
            .form(form)
            .timeout(REQUEST_TIME)
            .send()
            .await
            .map_err(unreachable)?;
        let status = r.status().as_u16();
        let wait = retry_after(&r);
        match status {
            200 => r.json().await.map_err(|_| Error::Unreadable),
            429 => Err(Error::RateLimited(wait.unwrap_or(60))),
            500.. => Err(Error::Server(status)),
            _ => {
                let body: Value = r.json().await.unwrap_or_default();
                Err(match body["error"].as_str() {
                    Some("invalid_grant") => Error::ConsentNeeded,
                    Some(e @ ("invalid_client" | "unauthorized_client")) => {
                        Error::BadApp(e.to_string())
                    }
                    _ => Error::Refused(status),
                })
            }
        }
    }

    fn client(&self) -> Result<reqwest::Client, Error> {
        self.http
            .client()
            .map_err(|b| Error::Network(b.cause.to_string()))
    }

    /// A token that is good now. `rejected`: the one Spotify just refused.
    async fn token(&self, rejected: Option<&str>) -> Result<String, Error> {
        let _held = self.changing.lock().await;
        let (saved, consent_needed) = {
            let i = self.lock();
            (i.saved.clone(), i.consent_needed)
        };
        let Some(tokens) = &saved.tokens else {
            return Err(if consent_needed {
                Error::ConsentNeeded
            } else {
                Error::NotConnected
            });
        };
        if tokens.expires > now() + 60 && rejected != Some(tokens.access.as_str()) {
            return Ok(tokens.access.clone());
        }
        let answer = self
            .token_request(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &tokens.refresh),
                ("client_id", &saved.client_id),
            ])
            .await;
        match answer {
            Ok(a) => {
                let access = a.access_token.clone();
                let saved = Saved {
                    client_id: saved.client_id,
                    tokens: Some(Tokens {
                        access: a.access_token,
                        // Only sent when it changes.
                        refresh: a.refresh_token.unwrap_or_else(|| tokens.refresh.clone()),
                        expires: now() + a.expires_in,
                        scope: a.scope.unwrap_or_else(|| tokens.scope.clone()),
                    }),
                };
                // It works until dsone closes: say so in the log and go on.
                if let Err(e) = self.save(&saved) {
                    log::warn!("[spotify] {e}");
                }
                self.lock().saved = saved;
                Ok(access)
            }
            Err(Error::ConsentNeeded) => {
                let forgotten = Saved {
                    client_id: saved.client_id,
                    tokens: None,
                };
                if let Err(e) = self.replace(forgotten, true) {
                    log::warn!("[spotify] {e}");
                }
                Err(Error::ConsentNeeded)
            }
            // Network, 429, 5xx, wrong app: the refresh token may still be good.
            Err(e) => Err(e),
        }
    }

    // ---- Requests ----

    fn check_paused(&self, group: &str) -> Result<(), Error> {
        let mut i = self.lock();
        let Some(&(until, quota)) = i.paused.get(group) else {
            return Ok(());
        };
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            i.paused.remove(group);
            return Ok(());
        }
        let left = left.as_secs() + 1;
        Err(if quota {
            Error::Quota(left)
        } else {
            Error::RateLimited(left)
        })
    }

    fn pause(&self, group: &str, seconds: u64, quota: bool) {
        // A year at most: `Instant` overflows on absurd values.
        let wait = Duration::from_secs(seconds.min(365 * 86400));
        self.lock()
            .paused
            .insert(group.to_string(), (Instant::now() + wait, quota));
    }

    /// `path` starts with `/` and is already encoded. An empty answer is `Null`.
    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, Error> {
        let group = group(path.split('?').next().unwrap_or_default());
        let mut rejected: Option<String> = None;
        let mut waited = false;
        loop {
            self.check_paused(&group)?;
            let token = self.token(rejected.as_deref()).await?;
            let mut request = self
                .client()?
                .request(method.clone(), format!("{}{path}", self.endpoints.api))
                .bearer_auth(&token)
                .timeout(REQUEST_TIME);
            if let Some(body) = body {
                request = request.json(body);
            } else if method != Method::GET {
                // No body, and servers refuse a PUT that does not say so.
                request = request.header("Content-Length", "0");
            }
            let r = request.send().await.map_err(unreachable)?;
            let status = r.status().as_u16();
            match status {
                200..=299 => {
                    let body = r.bytes().await.map_err(unreachable)?;
                    if body.is_empty() || method != Method::GET {
                        return Ok(Value::Null);
                    }
                    return serde_json::from_slice(&body).map_err(|_| Error::Unreadable);
                }
                401 if rejected.is_none() => rejected = Some(token),
                401 => {
                    self.lock().consent_needed = true;
                    return Err(Error::ConsentNeeded);
                }
                429 => {
                    let wait = retry_after(&r);
                    let body: Value = r.json().await.unwrap_or_default();
                    if body["error"]["reason"].as_str() == Some("QUOTA_EXCEEDED") {
                        let wait = wait.unwrap_or(3600);
                        self.pause(&group, wait, true);
                        return Err(Error::Quota(wait));
                    }
                    let wait = wait.unwrap_or(1);
                    if waited || wait > SHORT_WAIT {
                        self.pause(&group, wait, false);
                        return Err(Error::RateLimited(wait));
                    }
                    waited = true;
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                }
                403 => {
                    let body: Value = r.json().await.unwrap_or_default();
                    let why = body["error"]["message"].as_str().unwrap_or("no access");
                    return Err(Error::Forbidden(why.chars().take(200).collect()));
                }
                404 => return Err(Error::NotFound),
                500.. => return Err(Error::Server(status)),
                _ => return Err(Error::Refused(status)),
            }
        }
    }

    async fn get(&self, path: &str) -> Result<Value, Error> {
        let epoch = {
            let i = self.lock();
            if let Some((at, v)) = i.cache.get(path) {
                if at.elapsed() < CACHE_TIME {
                    return Ok(v.clone());
                }
            }
            i.epoch
        };
        let v = self.request(Method::GET, path, None).await?;
        let mut i = self.lock();
        if i.epoch == epoch {
            i.cache.retain(|_, (at, _)| at.elapsed() < CACHE_TIME);
            if i.cache.len() >= CACHE_MAX {
                i.cache.clear();
            }
            i.cache
                .insert(path.to_string(), (Instant::now(), v.clone()));
        }
        Ok(v)
    }

    async fn list(&self, path: &str, inner: Option<&str>) -> Result<Page, Error> {
        page(&self.get(path).await?, inner).ok_or(Error::Unreadable)
    }

    // ---- Catalogue ----

    /// One page per kind asked for, in the same order. Spotify gives 10 results
    /// per kind at most, and nothing past the 1000th.
    pub async fn search(
        &self,
        query: &str,
        kinds: &[Kind],
        cursor: Option<&str>,
    ) -> Result<Vec<Page>, Error> {
        const LIMIT: u32 = 10;
        let query = query.trim();
        if query.is_empty() || kinds.is_empty() {
            return Err(Error::Invalid);
        }
        let types: Vec<_> = kinds.iter().map(|k| k.name()).collect();
        let v = self
            .get(&format!(
                "/search?q={}&type={}&limit={LIMIT}&offset={}",
                encode(query),
                types.join(","),
                offset(cursor)?
            ))
            .await?;
        kinds
            .iter()
            .map(|k| {
                let mut p = page(&v[format!("{}s", k.name())], None).ok_or(Error::Unreadable)?;
                p.next = p
                    .next
                    .filter(|n| n.parse::<u32>().is_ok_and(|n| n + LIMIT <= 1000));
                Ok(p)
            })
            .collect()
    }

    pub async fn playlists(&self, cursor: Option<&str>) -> Result<Page, Error> {
        let path = format!("/me/playlists?limit=50&offset={}", offset(cursor)?);
        self.list(&path, None).await
    }

    pub async fn collection(&self, kind: Kind, id: &str) -> Result<Collection, Error> {
        let id = id_ok(id)?;
        let (path, key, inner) = match kind {
            Kind::Album => (format!("/albums/{id}"), "tracks", None),
            Kind::Playlist => (format!("/playlists/{id}"), "items", Some("item")),
            _ => return Err(Error::Invalid),
        };
        let v = self.get(&path).await?;
        Ok(Collection {
            entry: entry(&v).ok_or(Error::Unreadable)?,
            tracks: page(&v[key], inner),
        })
    }

    /// The following tracks of an album or a playlist.
    pub async fn tracks(&self, kind: Kind, id: &str, cursor: Option<&str>) -> Result<Page, Error> {
        let (id, offset) = (id_ok(id)?, offset(cursor)?);
        match kind {
            Kind::Album => {
                let path = format!("/albums/{id}/tracks?limit=50&offset={offset}");
                self.list(&path, None).await
            }
            Kind::Playlist => {
                let path = format!("/playlists/{id}/items?limit=100&offset={offset}");
                self.list(&path, Some("item")).await
            }
            _ => Err(Error::Invalid),
        }
    }

    pub async fn artist(&self, id: &str) -> Result<model::Entry, Error> {
        let v = self.get(&format!("/artists/{}", id_ok(id)?)).await?;
        entry(&v).ok_or(Error::Unreadable)
    }

    pub async fn artist_albums(&self, id: &str, cursor: Option<&str>) -> Result<Page, Error> {
        let path = format!(
            "/artists/{}/albums?include_groups=album,single,compilation&limit=10&offset={}",
            id_ok(id)?,
            offset(cursor)?
        );
        self.list(&path, None).await
    }

    // ---- Library ----

    pub async fn saved(&self, kind: Kind, cursor: Option<&str>) -> Result<Page, Error> {
        match kind {
            Kind::Track | Kind::Album => {
                let path = format!("/me/{}s?limit=50&offset={}", kind.name(), offset(cursor)?);
                self.list(&path, Some(kind.name())).await
            }
            Kind::Artist => {
                let mut path = "/me/following?type=artist&limit=50".to_string();
                if let Some(after) = cursor {
                    if !cursor_ok(after) {
                        return Err(Error::Invalid);
                    }
                    path.push_str(&format!("&after={after}"));
                }
                page(&self.get(&path).await?["artists"], None).ok_or(Error::Unreadable)
            }
            Kind::Playlist => self.playlists(cursor).await,
        }
    }

    /// Which of these are in the library, in the same order.
    pub async fn contains(&self, uris: &[String]) -> Result<Vec<bool>, Error> {
        let mut out = Vec::with_capacity(uris.len());
        // 40 at most per request.
        for part in uris.chunks(40) {
            let path = format!("/me/library/contains?uris={}", library_uris(part)?);
            let answer: Vec<bool> =
                serde_json::from_value(self.get(&path).await?).map_err(|_| Error::Unreadable)?;
            if answer.len() != part.len() {
                return Err(Error::Unreadable);
            }
            out.extend(answer);
        }
        Ok(out)
    }

    pub async fn set_saved(&self, uri: &str, saved: bool) -> Result<(), Error> {
        let uri = library_uris(&[uri.to_string()])?;
        let method = if saved { Method::PUT } else { Method::DELETE };
        self.request(method, &format!("/me/library?uris={uri}"), None)
            .await?;
        let mut i = self.lock();
        i.epoch += 1;
        i.cache.retain(|path, _| !path.starts_with("/me/"));
        Ok(())
    }
}

// ---- Playback ----

impl WebApi {
    /// Spotify's id of the device called `name`. Never another one: the music
    /// would start elsewhere in the house.
    pub async fn device(&self, name: &str) -> Result<String, Error> {
        let allowed = match &self.lock().saved.tokens {
            Some(t) => ["user-read-playback-state", "user-modify-playback-state"]
                .iter()
                .all(|s| t.scope.split(' ').any(|have| have == *s)),
            None => return Err(Error::NotConnected),
        };
        if !allowed {
            return Err(Error::Permission);
        }
        let v = self
            .request(Method::GET, "/me/player/devices", None)
            .await?;
        let all = v["devices"].as_array().ok_or(Error::Unreadable)?;
        let named: Vec<_> = all.iter().filter(|d| d["name"] == name).collect();
        let device = match named[..] {
            [] => return Err(Error::Device("does not list this device yet")),
            [only] => only,
            _ => named
                .into_iter()
                .find(|d| d["is_active"] == true)
                .ok_or(Error::Device("lists several devices with this name"))?,
        };
        match device["id"].as_str() {
            Some(id) if device["is_restricted"] != true => Ok(id.to_string()),
            _ => Err(Error::Device(
                "does not let apps start music on this device",
            )),
        }
    }

    /// Plays an album or a playlist from one of its tracks. Spotify Premium
    /// only, as Soloist is. A track that is there twice starts at the first.
    pub async fn start_at(&self, device: &str, context: &str, item: &str) -> Result<(), Error> {
        let is = |uri: &str, kinds: [&str; 2]| {
            super::playable_uri(uri).as_deref() == Some(uri)
                && kinds.iter().any(|k| uri.split(':').nth(1) == Some(k))
        };
        if !is(context, ["album", "playlist"]) || !is(item, ["track", "episode"]) {
            return Err(Error::Invalid);
        }
        let path = format!("/me/player/play?device_id={}", encode(device));
        let body = serde_json::json!({ "context_uri": context, "offset": { "uri": item } });
        self.request(Method::PUT, &path, Some(&body)).await?;
        Ok(())
    }
}

/// Tracks, albums and artists: the ones our permissions cover.
fn library_uris(uris: &[String]) -> Result<String, Error> {
    let known = |u: &String| {
        super::playable_uri(u).as_ref() == Some(u)
            && ["track", "album", "artist"]
                .iter()
                .any(|k| u.starts_with(&format!("spotify:{k}:")))
    };
    if uris.is_empty() || !uris.iter().all(known) {
        return Err(Error::Invalid);
    }
    Ok(encode(&uris.join(",")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Track,
    Album,
    Artist,
    Playlist,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Album => "album",
            Self::Artist => "artist",
            Self::Playlist => "playlist",
        }
    }
}
