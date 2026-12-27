//! Against a local server that answers what it is told to, in order.

use super::*;
use crate::proxy::{HostCaps, ProxyPlan};
use serde_json::json;
use std::collections::VecDeque;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const APP: &str = "0123456789abcdef0123456789abcdef";
const ID: &str = "2up3OPMp9Tb4dAKM2erWXQ";

type Script = Arc<Mutex<VecDeque<(u16, &'static str, String)>>>;

pub struct Fake {
    base: String,
    script: Script,
    seen: Arc<Mutex<Vec<String>>>,
}

async fn read_http(s: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = s.read(&mut chunk).await.unwrap_or(0);
        buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&buf).to_string();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let want = head
                .lines()
                .filter_map(|l| l.split_once(": "))
                .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, v)| v.parse().ok())
                .unwrap_or(0);
            if body.len() >= want {
                return text;
            }
        }
        if n == 0 {
            return text;
        }
    }
}

impl Fake {
    pub async fn start() -> Self {
        let l = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let (script, seen) = (Script::default(), Arc::<Mutex<Vec<String>>>::default());
        let (script2, seen2) = (script.clone(), seen.clone());
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let (script, seen) = (script2.clone(), seen2.clone());
                tokio::spawn(async move {
                    let request = read_http(&mut s).await;
                    seen.lock().unwrap().push(request);
                    let (status, headers, body) = script.lock().unwrap().pop_front().unwrap_or((
                        418,
                        "",
                        "not expected".into(),
                    ));
                    let answer = format!(
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n{headers}Connection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(answer.as_bytes()).await;
                });
            }
        });
        Self { base, script, seen }
    }

    pub fn answer(&self, status: u16, headers: &'static str, body: impl ToString) -> &Self {
        self.script
            .lock()
            .unwrap()
            .push_back((status, headers, body.to_string()));
        self
    }

    fn tokens(&self, access: &str, refresh: Option<&str>) -> &Self {
        let mut v = json!({"access_token": access, "token_type": "Bearer", "expires_in": 3600});
        if let Some(r) = refresh {
            v["refresh_token"] = json!(r);
        }
        self.answer(200, "", v)
    }

    pub fn requests(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    fn api(&self, dir: &Path) -> WebApi {
        let http = ProxiedHttp::from_plan(&ProxyPlan::Direct, &HostCaps::assume_all_present());
        WebApi::with_endpoints(
            dir,
            Arc::new(Crypto::for_test()),
            http,
            Endpoints {
                accounts: self.base.clone(),
                api: self.base.clone(),
            },
        )
    }

    /// Already connected; `expires` in seconds from now.
    pub fn connected(&self, dir: &Path, expires: u64) -> WebApi {
        let api = self.api(dir);
        api.replace(
            Saved {
                client_id: APP.into(),
                tokens: Some(Tokens {
                    access: "ACCESS-1".into(),
                    refresh: "REFRESH-1".into(),
                    expires: now() + expires,
                    scope: SCOPES.into(),
                }),
            },
            false,
        )
        .unwrap();
        api
    }
}

fn empty_page() -> Value {
    json!({"items": [], "total": 0, "offset": 0, "next": null})
}

fn param(url: &str, name: &str) -> String {
    url.split(['?', '&'])
        .find_map(|p| p.strip_prefix(&format!("{name}=")))
        .unwrap()
        .to_string()
}

/// Plays the browser: visits the redirect address with these queries, in order.
fn browser(url: &str, queries: Vec<String>) {
    let redirect = param(url, "redirect_uri")
        .replace("%3A", ":")
        .replace("%2F", "/");
    let host = redirect
        .strip_prefix("http://")
        .and_then(|r| r.strip_suffix("/callback"))
        .unwrap()
        .to_string();
    tokio::spawn(async move {
        for q in queries {
            let mut s = TcpStream::connect(&host).await.unwrap();
            s.write_all(format!("GET /callback?{q} HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes())
                .await
                .unwrap();
            let mut out = String::new();
            let _ = s.read_to_string(&mut out).await;
        }
    });
}

#[tokio::test]
async fn signing_in_checks_state_proves_pkce_and_encrypts_the_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    fake.tokens("SECRET-A", Some("SECRET-R"));
    let api = fake.api(dir.path());
    let mut challenge = String::new();
    api.connect(APP, |url| {
        assert_eq!(param(url, "code_challenge_method"), "S256");
        assert_eq!(param(url, "client_id"), APP);
        assert!(!url.contains("secret"));
        challenge = param(url, "code_challenge");
        let state = param(url, "state");
        browser(
            url,
            vec![
                "code=EVIL&state=wrong".into(),
                "error=access_denied&state=wrong".into(),
                format!("code=GOOD&state={state}"),
            ],
        );
        Ok(())
    })
    .await
    .unwrap();

    let requests = fake.requests();
    assert_eq!(requests.len(), 1, "a wrong state is never exchanged");
    let form = requests[0].split("\r\n\r\n").nth(1).unwrap();
    assert!(form.contains("code=GOOD") && !requests[0].contains("Authorization"));
    use base64::Engine;
    use sha2::Digest;
    let verifier = form
        .split('&')
        .find_map(|p| p.strip_prefix("code_verifier="))
        .unwrap();
    assert_eq!(
        challenge,
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier))
    );
    assert!(api.connection().connected);

    let raw = std::fs::read(WebApi::file(&api.paths)).unwrap();
    assert!(crate::crypto::is_encrypted(&raw));
    let raw = String::from_utf8_lossy(&raw);
    assert!(!raw.contains("SECRET") && !raw.contains(APP));
    assert!(!format!("{:?}", api.lock().saved).contains("SECRET"));
    // Still there after a restart.
    assert!(fake.api(dir.path()).connection().connected);
}

#[tokio::test]
async fn a_refusal_ends_the_sign_in_and_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.api(dir.path());
    let r = api
        .connect(APP, |url| {
            let state = param(url, "state");
            browser(url, vec![format!("error=access_denied&state={state}")]);
            Ok(())
        })
        .await;
    assert_eq!(r, Err(Error::Declined));
    assert!(!api.connection().connected && fake.requests().is_empty());
}

#[tokio::test]
async fn a_new_sign_in_or_a_cancellation_ends_the_previous_one() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = Arc::new(fake.api(dir.path()));
    for _ in 0..2 {
        let (opened, wait) = tokio::sync::oneshot::channel();
        let api2 = api.clone();
        let task = tokio::spawn(async move {
            api2.connect(APP, |_| {
                let _ = opened.send(());
                Ok(())
            })
            .await
        });
        wait.await.unwrap();
        api.cancel_login();
        assert_eq!(task.await.unwrap(), Err(Error::Cancelled));
    }
}

#[tokio::test]
async fn something_else_than_a_client_id_never_opens_the_browser() {
    let dir = tempfile::tempdir().unwrap();
    let api = Fake::start().await.api(dir.path());
    for id in ["", "abc", &format!("{}&", &APP[..31])] {
        let r = api.connect(id, |_| panic!("opened")).await;
        assert!(matches!(r, Err(Error::BadApp(_))));
    }
}

#[tokio::test]
async fn an_expired_token_is_renewed_once_for_everyone() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.connected(dir.path(), 0);
    fake.tokens("ACCESS-2", Some("REFRESH-2"))
        .answer(200, "", empty_page())
        .answer(200, "", json!({"artists": empty_page()}));
    let (a, b) = tokio::join!(api.saved(Kind::Track, None), api.saved(Kind::Artist, None));
    // Either order: only the count and the token matter here.
    assert!(a.is_ok() || b.is_ok());
    let r = fake.requests();
    assert_eq!(r.iter().filter(|r| r.contains("/api/token")).count(), 1);
    assert!(r[0].contains("refresh_token=REFRESH-1") && r[0].contains(APP));
    assert!(r[1]
        .to_lowercase()
        .contains("authorization: bearer access-2"));
    let again = fake.api(dir.path());
    let saved = again.lock().saved.tokens.clone().unwrap();
    assert_eq!(saved.refresh, "REFRESH-2");
}

#[tokio::test]
async fn a_refresh_token_that_is_not_replaced_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.connected(dir.path(), 0);
    fake.tokens("ACCESS-2", None).answer(200, "", empty_page());
    api.playlists(None).await.unwrap();
    assert_eq!(
        api.lock().saved.tokens.clone().unwrap().refresh,
        "REFRESH-1"
    );
}

#[tokio::test]
async fn a_401_renews_and_retries_once_only() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.connected(dir.path(), 3600);
    fake.answer(401, "", "{}")
        .tokens("ACCESS-2", None)
        .answer(200, "", empty_page());
    api.playlists(None).await.unwrap();
    assert_eq!(fake.requests().len(), 3);

    fake.answer(401, "", "{}")
        .tokens("ACCESS-3", None)
        .answer(401, "", "{}");
    assert_eq!(
        api.saved(Kind::Track, None).await,
        Err(Error::ConsentNeeded)
    );
    assert_eq!(fake.requests().len(), 6);
    assert!(api.connection().consent_needed);
}

#[tokio::test]
async fn invalid_grant_asks_for_consent_and_forgets_the_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.connected(dir.path(), 0);
    fake.answer(400, "", json!({"error": "invalid_grant"}));
    assert_eq!(api.playlists(None).await, Err(Error::ConsentNeeded));
    let c = api.connection();
    assert!(!c.connected && c.consent_needed && c.client_id == APP);
    // Nothing more is sent, and it says the same thing.
    assert_eq!(api.playlists(None).await, Err(Error::ConsentNeeded));
    assert_eq!(fake.requests().len(), 1);
    assert!(!fake.api(dir.path()).connection().connected);
}

#[tokio::test]
async fn trouble_while_renewing_keeps_the_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.connected(dir.path(), 0);
    fake.answer(503, "", "")
        .answer(429, "Retry-After: 7\r\n", "{}")
        .answer(400, "", json!({"error": "invalid_client"}))
        .answer(200, "", "<html>");
    assert_eq!(api.playlists(None).await, Err(Error::Server(503)));
    assert_eq!(api.playlists(None).await, Err(Error::RateLimited(7)));
    assert!(matches!(api.playlists(None).await, Err(Error::BadApp(_))));
    assert_eq!(api.playlists(None).await, Err(Error::Unreadable));
    let kept = fake.api(dir.path()).lock().saved.tokens.clone().unwrap();
    assert_eq!(kept.refresh, "REFRESH-1");
}

#[tokio::test]
async fn no_network_keeps_the_tokens_and_does_not_leak_the_request() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let mut api = fake.connected(dir.path(), 3600);
    api.endpoints.api = "http://127.0.0.1:1".into();
    let Err(Error::Network(e)) = api.search("private words", &[Kind::Track], None).await else {
        panic!("expected a network error");
    };
    assert!(!e.contains("private") && !e.contains("ACCESS"));
    assert!(api.connection().connected);
}

#[tokio::test]
async fn a_reached_quota_stops_that_kind_of_request() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.connected(dir.path(), 3600);
    fake.answer(
        429,
        "Retry-After: 7200\r\n",
        json!({"error": {"status": 429, "reason": "QUOTA_EXCEEDED"}}),
    );
    let search = || api.search("x", &[Kind::Track], None);
    assert_eq!(search().await, Err(Error::Quota(7200)));
    assert!(matches!(search().await, Err(Error::Quota(_))));
    assert_eq!(fake.requests().len(), 1, "no request while it lasts");
    // The rest still works.
    fake.answer(200, "", empty_page());
    api.playlists(None).await.unwrap();
}

#[tokio::test]
async fn a_rate_limit_is_waited_for_once() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.connected(dir.path(), 3600);
    fake.answer(429, "Retry-After: 1\r\n", "{}")
        .answer(200, "", empty_page());
    let start = Instant::now();
    api.playlists(None).await.unwrap();
    assert!(start.elapsed() >= Duration::from_secs(1));

    fake.answer(429, "Retry-After: 0\r\n", "{}")
        .answer(429, "Retry-After: 30\r\n", "{}");
    assert_eq!(
        api.saved(Kind::Track, None).await,
        Err(Error::RateLimited(30))
    );
    assert_eq!(fake.requests().len(), 4);
    // A long wait is said, not endured.
    fake.answer(429, "Retry-After: 600\r\n", "{}");
    assert_eq!(
        api.saved(Kind::Album, None).await,
        Err(Error::RateLimited(600))
    );
}

#[tokio::test]
async fn other_failures_are_told_apart_and_not_retried() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.connected(dir.path(), 3600);
    let no = json!({"error": {"status": 403, "message": "User not registered"}});
    for (status, body, want) in [
        (
            403,
            no.to_string(),
            Error::Forbidden("User not registered".into()),
        ),
        (404, "".into(), Error::NotFound),
        (502, "".into(), Error::Server(502)),
        (400, "".into(), Error::Refused(400)),
        (200, "<html>".into(), Error::Unreadable),
        (200, "{}".into(), Error::Unreadable),
    ] {
        fake.answer(status, "", body);
        assert_eq!(api.playlists(None).await, Err(want));
    }
    assert_eq!(fake.requests().len(), 6);
    assert!(api.connection().connected);
}

#[tokio::test]
async fn search_respects_spotifys_limits() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.connected(dir.path(), 3600);
    let more = json!({"items": vec![Value::Null; 10], "offset": 990, "total": 5000, "next": "x"});
    fake.answer(200, "", json!({"tracks": more, "albums": empty_page()}));
    let r = api
        .search(" a&b é ", &[Kind::Track, Kind::Album], Some("990"))
        .await
        .unwrap();
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].next, None, "nothing past the 1000th");
    assert!(fake.requests()[0]
        .starts_with("GET /search?q=a%26b%20%C3%A9&type=track,album&limit=10&offset=990 "));
    assert_eq!(
        api.search(" ", &[Kind::Track], None).await,
        Err(Error::Invalid)
    );
    assert_eq!(
        api.search("a", &[Kind::Track], Some("1&x=")).await,
        Err(Error::Invalid)
    );
}

#[tokio::test]
async fn a_playlist_without_its_contents_is_still_shown() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.connected(dir.path(), 3600);
    let head = json!({"uri": format!("spotify:playlist:{ID}"), "name": "P"});
    fake.answer(200, "", &head);
    let c = api.collection(Kind::Playlist, ID).await.unwrap();
    assert!(c.tracks.is_none() && c.entry.playable);

    fake.answer(
        200,
        "",
        json!({"items": [{"added_at": "x", "item": {"uri": format!("spotify:track:{ID}")}}],
               "offset": 100, "total": 300, "next": "x"}),
    );
    let p = api.tracks(Kind::Playlist, ID, Some("100")).await.unwrap();
    assert_eq!((p.items.len(), p.next.as_deref()), (1, Some("101")));
    assert!(fake.requests()[1].starts_with(&format!("GET /playlists/{ID}/items?limit=100")));
    assert_eq!(
        api.collection(Kind::Album, "../me").await,
        Err(Error::Invalid)
    );
}

#[tokio::test]
async fn saving_uses_the_common_library_and_refreshes_it() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.connected(dir.path(), 3600);
    let uri = format!("spotify:track:{ID}");
    fake.answer(200, "", json!([false]))
        .answer(200, "", "")
        .answer(200, "", json!([true]))
        .answer(200, "", "");
    let has = || api.contains(std::slice::from_ref(&uri));
    assert_eq!(has().await, Ok(vec![false]));
    assert_eq!(has().await, Ok(vec![false]), "kept");
    api.set_saved(&uri, true).await.unwrap();
    assert_eq!(has().await, Ok(vec![true]));
    api.set_saved(&uri, false).await.unwrap();
    let r = fake.requests();
    assert_eq!(r.len(), 4);
    assert!(r[1].starts_with("PUT /me/library?uris=spotify%3Atrack%3A"));
    assert!(r[1].to_lowercase().contains("content-length: 0"));
    assert!(r[3].starts_with("DELETE /me/library?uris="));
    assert_eq!(
        api.set_saved(&format!("spotify:playlist:{ID}"), true).await,
        Err(Error::Invalid)
    );
}

fn device(id: &str, name: &str, active: bool, restricted: bool) -> Value {
    json!({"id": id, "name": name, "is_active": active, "is_restricted": restricted})
}

#[tokio::test]
async fn an_album_starts_at_the_chosen_track_on_this_device_only() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.connected(dir.path(), 3600);
    let (album, track) = (format!("spotify:album:{ID}"), format!("spotify:track:{ID}"));
    fake.answer(
        200,
        "",
        json!({"devices": [device("phone", "Phone", true, false), device("a/b", "dsone", false, false)]}),
    )
    .answer(204, "", "");
    let id = api.device("dsone").await.unwrap();
    api.start_at(&id, &album, &track).await.unwrap();
    let r = fake.requests();
    assert!(r[0].starts_with("GET /me/player/devices "));
    assert!(r[1].starts_with("PUT /me/player/play?device_id=a%2Fb "));
    let body: Value = serde_json::from_str(r[1].split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(
        body,
        json!({"context_uri": album, "offset": {"uri": track}})
    );
    // Only albums and playlists have a starting point, and it is an item.
    for (context, item) in [
        (format!("spotify:artist:{ID}"), track.clone()),
        (album.clone(), album.clone()),
        ("spotify:album:x".into(), track.clone()),
    ] {
        let r = api.start_at(&id, &context, &item).await;
        assert_eq!(r, Err(Error::Invalid));
    }
    assert_eq!(fake.requests().len(), 2);
}

#[tokio::test]
async fn an_uncertain_or_closed_device_is_never_commanded() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.connected(dir.path(), 3600);
    let list = |d: Vec<Value>| json!({ "devices": d });
    let on = device("1", "dsone", true, false);
    let off = device("2", "dsone", false, false);
    let no_id = json!({"id": null, "name": "dsone", "is_active": true});
    fake.answer(200, "", list(vec![off.clone(), on.clone()]))
        .answer(200, "", list(vec![off.clone(), off]))
        .answer(200, "", list(vec![device("3", "dsone", true, true)]))
        .answer(200, "", list(vec![no_id]))
        .answer(200, "", list(vec![device("4", "Phone", true, false)]));
    assert_eq!(api.device("dsone").await, Ok("1".into()));
    for _ in 0..4 {
        assert!(matches!(api.device("dsone").await, Err(Error::Device(_))));
    }
}

#[tokio::test]
async fn a_library_connected_before_this_permission_keeps_working() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.connected(dir.path(), 3600);
    let mut saved = api.lock().saved.clone();
    // As an earlier dsone wrote it.
    let mut old = serde_json::to_value(&saved).unwrap();
    old["tokens"].as_object_mut().unwrap().remove("scope");
    saved = serde_json::from_value(old).unwrap();
    api.replace(saved, false).unwrap();
    assert_eq!(api.device("dsone").await, Err(Error::Permission));
    assert!(fake.requests().is_empty());
    let c = api.connection();
    assert!(c.connected && !c.consent_needed);
}

#[tokio::test]
async fn disconnecting_forgets_the_account_but_not_the_client_id() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start().await;
    let api = fake.connected(dir.path(), 3600);
    fake.answer(200, "", empty_page());
    api.playlists(None).await.unwrap();
    api.disconnect().await.unwrap();
    assert_eq!(api.playlists(None).await, Err(Error::NotConnected));
    assert_eq!(fake.requests().len(), 1);
    let again = fake.api(dir.path()).connection();
    assert!(!again.connected && again.client_id == APP);
}

#[test]
fn errors_reach_the_interface_as_kind_and_message() {
    let v = serde_json::to_value(Error::Quota(7200)).unwrap();
    assert_eq!(v["kind"], "Quota");
    assert!(v["message"].as_str().unwrap().contains("in 2 hours"));
}
