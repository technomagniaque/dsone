//! Spotify through Soloist, Spotify's own player, played by dsone's engine.
//!
//! Soloist decodes and talks to Spotify; it plays into a virtual sound card
//! (`bridge`) that dsone's audio engine reads like any other stream. Every
//! setting of the "Audio output" page therefore applies: exclusive ALSA,
//! bit-perfect, buffer, resampler, dither, fallback, volume.
//!
//! Isolation: everything about Spotify lives in `services/spotify/`. Nothing
//! here reads or writes another service's session, settings or queue, and
//! Spotify's queue stays inside Soloist.
//!
//! Left out unless built with the `spotify` feature: Spotify's terms do not
//! allow a published build that also plays other services. The state then says
//! `supported: false`, the interface shows nothing of it, and nothing starts.
#![cfg_attr(
    not(all(target_os = "linux", feature = "spotify")),
    allow(dead_code, unused_imports, unused_variables)
)]

#[cfg(all(target_os = "linux", feature = "spotify"))]
mod bridge;
mod gate;
mod protocol;
mod restarts;
mod soloist;
pub mod webapi;

use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::{mpsc, Notify};
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

use gate::Gate;
pub use protocol::playable_uri;
use protocol::{command, Playback, Status};
use restarts::Restarts;
use soloist::Paths;

use crate::crypto::Crypto;
use crate::proxy_http::ProxiedHttp;

#[cfg(all(target_os = "linux", feature = "spotify"))]
use bridge::{Bridge, BridgeStats};

const ABSENT: &str = "Spotify is not part of this build";
const SUPPORTED: bool = cfg!(all(target_os = "linux", feature = "spotify"));

/// PipeWire name of the virtual sound card.
#[cfg(all(target_os = "linux", feature = "spotify"))]
const NODE: &str = "dsone-spotify";

/// A reported position this far from the expected one is a jump, not drift.
const JUMP_MS: u64 = 150;
/// Once a second for each track, until Soloist gives its quality.
const QUALITY_TRIES: u32 = 20;

/// What the engine asks of the rest of dsone. A trait so the logic can be
/// tested without a window, a sound card or PipeWire.
#[async_trait::async_trait]
pub trait Host: Send + Sync + 'static {
    /// Close whatever another service was playing and play `url`.
    async fn begin(&self, url: &str) -> Result<(), String>;
    async fn pause(&self);
    async fn resume(&self);
    async fn end(&self);
    /// Current volume, 0 to 100.
    fn volume(&self) -> u8;
    /// Volume chosen in the Spotify app.
    fn volume_requested(&self, percent: u8);
    fn publish(&self, state: &SpotifyState);
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// Soloist is not installed.
    #[default]
    Missing,
    NeedsKey,
    Stopped,
    Starting,
    Running,
}

/// Everything the interface shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpotifyState {
    pub supported: bool,
    pub phase: Phase,
    pub version: Option<String>,
    /// Days before Spotify retires the installed version.
    pub days_left: Option<u32>,
    pub device_name: String,
    /// Start with dsone.
    pub enabled: bool,
    pub error: Option<String>,
    /// Spotify is what dsone's audio engine is playing.
    pub active: bool,
    pub playback: Playback,
    /// Every sample of this track was an exact 24-bit value.
    pub exact: Option<bool>,
    pub lost_frames: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    enabled: bool,
    device_name: String,
    key_saved: bool,
}

impl Default for Config {
    fn default() -> Self {
        let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        let host = host.trim();
        Self {
            enabled: true,
            device_name: if host.is_empty() {
                "dsone".into()
            } else {
                format!("dsone ({host})")
            },
            key_saved: false,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    None,
    Begin,
    Pause,
    Resume,
}

/// Who holds the audio engine. Spotify can be started from a phone, so taking
/// and giving back the engine is driven by what Soloist reports.
#[derive(Debug, Default)]
struct Session {
    active: bool,
    paused: bool,
    /// Another service took the engine while Soloist was still playing: ignore
    /// its "playing" until it has really stopped, or it would take it back.
    released: bool,
    /// Skipped or moved while paused: what the sound card still holds is old, so
    /// the stream is rebuilt instead of resumed.
    stale: bool,
    /// Volume last sent to Soloist. Reports are ignored until it echoes this,
    /// so its starting value (100 %) never reaches the speakers.
    sent_volume: Option<u8>,
    volume_synced: bool,
}

impl Session {
    fn on_status(&mut self, status: Status) -> Action {
        if status.is_running() {
            if self.released {
                Action::None
            } else if !self.active {
                self.active = true;
                self.paused = false;
                Action::Begin
            } else if self.paused {
                self.paused = false;
                self.resume_action()
            } else {
                Action::None
            }
        } else {
            self.released = false;
            if self.active && !self.paused {
                self.paused = true;
                Action::Pause
            } else {
                Action::None
            }
        }
    }

    fn resume_action(&mut self) -> Action {
        if std::mem::take(&mut self.stale) {
            Action::Begin
        } else {
            Action::Resume
        }
    }

    /// Gives the engine up. True when Soloist has to be told to pause.
    fn release(&mut self, status: Status) -> bool {
        self.active = false;
        self.paused = false;
        self.stale = false;
        self.released = status.is_running();
        self.released
    }

    /// The volume to apply, if the user changed it in the Spotify app.
    fn on_volume(&mut self, volume: u8) -> Option<u8> {
        if self.sent_volume == Some(volume) {
            self.volume_synced = true;
            return None;
        }
        self.volume_synced.then(|| {
            self.sent_volume = Some(volume);
            volume
        })
    }
}

#[derive(Default)]
struct Inner {
    /// Asked to run, and not to stop since.
    wanted: bool,
    restarts: Restarts,
    /// Counts what the user chose to play, on any service.
    choices: u64,
    state: SpotifyState,
    session: Session,
    config: Config,
}

struct Running {
    commands: mpsc::UnboundedSender<String>,
    cancel: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

pub struct SpotifyEngine {
    host: Arc<dyn Host>,
    paths: Paths,
    crypto: Arc<Crypto>,
    http: ProxiedHttp,
    inner: Arc<Mutex<Inner>>,
    running: tokio::sync::Mutex<Option<Running>>,
    url: Mutex<Option<String>>,
    gate: Arc<Gate>,
    /// Spotify stopped, or did not start, without being asked to.
    lost: Arc<Notify>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl SpotifyEngine {
    pub fn new(
        config_dir: &Path,
        crypto: Arc<Crypto>,
        http: ProxiedHttp,
        host: Arc<dyn Host>,
    ) -> Self {
        let paths = Paths::new(config_dir);
        let config: Config = std::fs::read(paths.config())
            .ok()
            .and_then(|d| crypto.decrypt(&d).ok())
            .and_then(|p| serde_json::from_slice(&p).ok())
            .unwrap_or_default();
        let engine = Self {
            host,
            paths,
            crypto,
            http,
            inner: Arc::default(),
            running: tokio::sync::Mutex::new(None),
            url: Mutex::new(None),
            gate: Arc::default(),
            lost: Arc::default(),
        };
        {
            let mut i = lock(&engine.inner);
            i.state.supported = SUPPORTED;
            i.state.device_name = config.device_name.clone();
            i.state.enabled = config.enabled;
            i.config = config;
            i.state.phase = engine.idle_phase(&i.config);
        }
        engine
    }

    fn idle_phase(&self, config: &Config) -> Phase {
        if !self.paths.binary().exists() {
            Phase::Missing
        } else if !config.key_saved {
            Phase::NeedsKey
        } else {
            Phase::Stopped
        }
    }

    pub fn state(&self) -> SpotifyState {
        lock(&self.inner).state.clone()
    }

    fn update(&self, f: impl FnOnce(&mut Inner)) {
        update(&self.inner, &*self.host, f);
    }

    fn save_config(&self) -> Result<(), String> {
        let config = lock(&self.inner).config.clone();
        self.paths.prepare().map_err(|e| e.to_string())?;
        let plain = serde_json::to_vec(&config).map_err(|e| e.to_string())?;
        let data = self.crypto.encrypt(&plain).map_err(|e| e.to_string())?;
        // Sibling file then rename: a crash must not leave half a file.
        let tmp = self.paths.config().with_extension("tmp");
        std::fs::write(&tmp, data)
            .and_then(|()| std::fs::rename(&tmp, self.paths.config()))
            .map_err(|e| e.to_string())
    }

    /// Downloads or updates Soloist from Spotify.
    pub async fn install(&self) -> Result<(), String> {
        if !SUPPORTED {
            return Err(ABSENT.into());
        }
        self.stop().await;
        let version = soloist::install(&self.paths, &self.http).await?;
        self.update(|i| {
            i.state.version = Some(version);
            i.state.error = None;
            i.state.phase = if i.config.key_saved {
                Phase::Stopped
            } else {
                Phase::NeedsKey
            };
        });
        Ok(())
    }

    pub async fn save_key(&self, key: &str) -> Result<(), String> {
        if !SUPPORTED {
            return Err(ABSENT.into());
        }
        // Soloist wants no other instance on its folder during the setup.
        self.stop().await;
        soloist::save_key(&self.paths, key).await?;
        lock(&self.inner).config.key_saved = true;
        self.save_config()?;
        self.update(|i| {
            i.state.phase = Phase::Stopped;
            i.state.error = None;
        });
        Ok(())
    }

    /// Turned on, installed and with its key: it can play, or will once
    /// started. `enabled` alone is true before Spotify was ever set up.
    pub fn is_ready_to_play(&self) -> bool {
        let i = lock(&self.inner);
        SUPPORTED && i.config.enabled && self.idle_phase(&i.config) == Phase::Stopped
    }

    pub async fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        lock(&self.inner).config.enabled = enabled;
        self.save_config()?;
        self.update(|i| i.state.enabled = enabled);
        if enabled {
            self.start().await
        } else {
            self.stop().await;
            Ok(())
        }
    }

    /// Starts with dsone, when the user set Spotify up, then brings it back each
    /// time it stops by accident.
    pub async fn autostart(&self) {
        if !SUPPORTED {
            return;
        }
        let (enabled, phase) = {
            let i = lock(&self.inner);
            (i.config.enabled, i.state.phase)
        };
        if phase != Phase::Missing {
            let version = soloist::version(&self.paths.binary()).await;
            self.update(|i| i.state.version = version);
        }
        if enabled && phase == Phase::Stopped {
            if let Err(e) = self.start().await {
                log::warn!("[spotify] not started: {e}");
                self.lost.notify_one();
            }
        }
        self.keep_running().await;
    }

    async fn keep_running(&self) {
        loop {
            self.lost.notified().await;
            lock(&self.inner).restarts.stopped(Instant::now());
            while self.may_restart() {
                let wait = lock(&self.inner).restarts.next_wait();
                let Some(wait) = wait else {
                    log::warn!("[spotify] still not running: left stopped");
                    break;
                };
                tokio::time::sleep(wait).await;
                match self.start_if_wanted().await {
                    Ok(()) => {
                        log::info!("[spotify] running again");
                        break;
                    }
                    Err(e) => log::warn!("[spotify] not started again: {e}"),
                }
            }
        }
    }

    /// Not when the user turned it off, nor for a version Spotify retired.
    fn may_restart(&self) -> bool {
        let i = lock(&self.inner);
        i.wanted && i.state.error != Some(soloist::Failure::Expired.to_string())
    }

    pub async fn start(&self) -> Result<(), String> {
        {
            let mut i = lock(&self.inner);
            i.wanted = true;
            i.restarts.asked();
        }
        self.start_if_wanted().await
    }

    #[cfg(not(all(target_os = "linux", feature = "spotify")))]
    async fn start_if_wanted(&self) -> Result<(), String> {
        Err(ABSENT.into())
    }

    #[cfg(all(target_os = "linux", feature = "spotify"))]
    async fn start_if_wanted(&self) -> Result<(), String> {
        let mut running = self.running.lock().await;
        if running.as_ref().is_some_and(|r| !r.task.is_finished()) {
            return Ok(());
        }
        if !lock(&self.inner).wanted {
            return Err("Spotify was turned off".into());
        }
        *running = None;
        let name = {
            let i = lock(&self.inner);
            match self.idle_phase(&i.config) {
                Phase::Missing => return Err("Soloist is not installed".into()),
                Phase::NeedsKey => return Err("The Soloist key is missing".into()),
                _ => i.config.device_name.clone(),
            }
        };
        self.update(|i| {
            i.state.phase = Phase::Starting;
            i.state.error = None;
        });
        match self.launch(&name).await {
            Ok(r) => {
                *running = Some(r);
                lock(&self.inner).restarts.started(Instant::now());
                Ok(())
            }
            Err(e) => {
                self.update(|i| {
                    i.state.phase = Phase::Stopped;
                    i.state.error = Some(e.clone());
                });
                Err(e)
            }
        }
    }

    #[cfg(all(target_os = "linux", feature = "spotify"))]
    async fn launch(&self, name: &str) -> Result<Running, String> {
        self.gate.reset();
        let gate = Arc::clone(&self.gate);
        let bridge = tokio::task::spawn_blocking(move || Bridge::start(NODE, gate))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("PipeWire: {e}"))?;
        let url = bridge.url().to_string();
        let soloist::Started {
            child,
            port,
            days_left,
        } = soloist::spawn(&self.paths, name, NODE)
            .await
            .map_err(|e| e.to_string())?;
        let socket = match tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}")).await
        {
            Ok((socket, _)) => socket,
            Err(e) => {
                soloist::stop(child).await;
                return Err(format!("Soloist does not answer: {e}"));
            }
        };
        *lock(&self.url) = Some(url.clone());
        let (commands, requests) = mpsc::unbounded_channel();
        let cancel = CancellationToken::new();
        let volume = self.host.volume();
        {
            let mut i = lock(&self.inner);
            i.session = Session {
                sent_volume: Some(volume),
                ..Default::default()
            };
            i.state.playback = Playback::default();
            i.state.days_left = days_left;
        }
        let _ = commands.send(command("set_volume", json!({ "volume": volume })));
        let task = tokio::spawn(supervise(
            Link {
                socket,
                requests,
                commands: commands.clone(),
                cancel: cancel.clone(),
                url,
                bridge,
            },
            child,
            Arc::clone(&self.inner),
            Arc::clone(&self.host),
            Arc::clone(&self.gate),
            Arc::clone(&self.lost),
        ));
        self.update(|i| i.state.phase = Phase::Running);
        Ok(Running {
            commands,
            cancel,
            task,
        })
    }

    pub async fn stop(&self) {
        lock(&self.inner).wanted = false;
        let running = self.running.lock().await.take();
        if let Some(r) = running {
            r.cancel.cancel();
            let _ = r.task.await;
        }
    }

    async fn send(&self, name: &str, fields: serde_json::Value) -> Result<(), String> {
        let running = self.running.lock().await;
        running
            .as_ref()
            .filter(|r| !r.task.is_finished())
            .and_then(|r| r.commands.send(command(name, fields)).ok())
            .ok_or_else(|| "Spotify is not running".to_string())
    }

    /// True while Spotify holds the audio engine: the transport commands then
    /// belong to it.
    pub fn is_active(&self) -> bool {
        lock(&self.inner).session.active
    }

    /// Starts a track, album, playlist or episode.
    pub async fn play(&self, uri: &str) -> Result<(), String> {
        let uri = playable_uri(uri).ok_or("This is not a Spotify link")?;
        self.prepare().await?;
        self.jump("play", json!({ "uri": uri })).await
    }

    /// Ready for a choice of the user's; its number tells whether a newer one
    /// came since.
    async fn prepare(&self) -> Result<u64, String> {
        self.start().await?;
        let mut i = lock(&self.inner);
        if !i.state.playback.logged_in {
            return Err("Choose dsone in the Spotify app first, to sign in".into());
        }
        i.session.released = false;
        i.choices += 1;
        Ok(i.choices)
    }

    /// Plays an album or a playlist from one of its tracks. Soloist has no
    /// command for it, so Spotify's Web API asks it of Soloist. When it cannot,
    /// the track plays alone, and the answer says why.
    pub async fn play_within(
        &self,
        api: &webapi::WebApi,
        uri: &str,
        context: &str,
    ) -> Result<Option<String>, String> {
        let choice = self.prepare().await?;
        let name = lock(&self.inner).state.device_name.clone();
        // Before the jump: what plays now goes on during this question.
        let device = api.device(&name).await;
        // The user may have chosen something else meanwhile, also elsewhere.
        let still_wanted = || lock(&self.inner).choices == choice;
        if !still_wanted() {
            return Ok(None);
        }
        let started = match device {
            Ok(id) => {
                let ask = async { api.start_at(&id, context, uri).await };
                self.jump_by(ask).await
            }
            Err(e) => Err(e),
        };
        let Err(why) = started else {
            return Ok(None);
        };
        log::info!("[spotify] only the track plays: {why}");
        if !still_wanted() {
            return Ok(None);
        }
        self.play(uri).await?;
        Ok(Some(why.to_string()))
    }

    pub async fn pause(&self) -> Result<(), String> {
        let was_playing = {
            let mut i = lock(&self.inner);
            i.session.active && !std::mem::replace(&mut i.session.paused, true)
        };
        if was_playing {
            self.host.pause().await;
        }
        self.send("pause", json!({})).await
    }

    /// Continues, taking the engine back if another service had it.
    pub async fn resume(&self) -> Result<(), String> {
        let action = {
            let mut i = lock(&self.inner);
            i.session.released = false;
            if i.session.active && std::mem::replace(&mut i.session.paused, false) {
                i.session.resume_action()
            } else {
                Action::None
            }
        };
        match action {
            Action::Resume => self.host.resume().await,
            Action::Begin => self.rebuild().await,
            Action::None | Action::Pause => {}
        }
        self.send("play", json!({})).await
    }

    pub async fn next(&self) -> Result<(), String> {
        self.jump("skip_next", json!({})).await
    }

    pub async fn previous(&self) -> Result<(), String> {
        self.jump("skip_prev", json!({})).await
    }

    pub async fn seek(&self, position_secs: f32) -> Result<(), String> {
        let ms = (position_secs.max(0.0) as f64 * 1000.0) as u64;
        self.jump("seek", json!({ "position_ms": ms })).await
    }

    pub async fn set_shuffle(&self, enabled: bool) -> Result<(), String> {
        self.send("set_shuffle", json!({ "enabled": enabled }))
            .await
    }

    /// 0 = off, 1 = the whole list, 2 = this track. Two commands, in the order
    /// Spotify documents.
    pub async fn set_repeat(&self, mode: u8) -> Result<(), String> {
        let (first, second) = match mode {
            0 => (("set_repeat_track", false), ("set_repeat_context", false)),
            1 => (("set_repeat_track", false), ("set_repeat_context", true)),
            _ => (("set_repeat_context", false), ("set_repeat_track", true)),
        };
        for (name, enabled) in [first, second] {
            self.send(name, json!({ "enabled": enabled })).await?;
        }
        Ok(())
    }

    /// Tells Spotify the volume dsone applies, so its app shows the right one.
    pub async fn volume_changed(&self, percent: u8) {
        lock(&self.inner).session.sent_volume = Some(percent);
        let _ = self.send("set_volume", json!({ "volume": percent })).await;
    }

    /// Where the current track is, in seconds.
    pub fn position_secs(&self) -> f32 {
        let i = lock(&self.inner);
        let p = &i.state.playback;
        let mut ms = p.position.at(now_ms());
        if let Some(d) = p.item.as_ref().map(|t| t.duration_ms).filter(|d| *d > 0) {
            ms = ms.min(d);
        }
        ms as f32 / 1000.0
    }

    /// Another service is about to play: let go of the engine and pause
    /// Soloist. Its queue and position stay where they are.
    pub async fn release(&self) {
        let mut must_pause = false;
        self.update(|i| {
            must_pause = i.session.release(i.state.playback.status);
            i.choices += 1;
        });
        if must_pause {
            let _ = self.send("pause", json!({})).await;
        }
    }

    /// Asks for another track or position. What is already on its way to the
    /// sound card is stale: the stream is rebuilt, which silences it at once,
    /// and the virtual card waits until Soloist has jumped. Nothing of the old
    /// track comes back, and nothing of the new one is lost.
    async fn jump(&self, name: &str, fields: serde_json::Value) -> Result<(), String> {
        self.jump_by(self.send(name, fields)).await
    }

    /// The same, asked for by `ask`.
    async fn jump_by<E>(&self, ask: impl Future<Output = Result<(), E>>) -> Result<(), E> {
        let playing = {
            let mut i = lock(&self.inner);
            i.session.stale |= i.session.active && i.session.paused;
            i.session.active && !i.session.paused
        };
        let ticket = self.gate.shut(playing);
        if let Err(e) = ask.await {
            self.gate.reset();
            return Err(e);
        }
        let gate = Arc::clone(&self.gate);
        tokio::spawn(async move { gate.open_when_done(ticket).await });
        if playing {
            self.rebuild().await;
        }
        Ok(())
    }

    async fn rebuild(&self) {
        let Some(url) = lock(&self.url).clone() else {
            return;
        };
        if let Err(e) = self.host.begin(&url).await {
            log::warn!("[spotify] stream not rebuilt: {e}");
            self.gate.reset();
        }
    }
}

/// Changes the state and tells the interface, once, if something changed.
fn update(inner: &Mutex<Inner>, host: &dyn Host, f: impl FnOnce(&mut Inner)) {
    let changed = {
        let mut i = lock(inner);
        let before = i.state.clone();
        f(&mut i);
        i.state.active = i.session.active;
        (i.state != before).then(|| i.state.clone())
    };
    if let Some(state) = changed {
        host.publish(&state);
    }
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Link {
    socket: Socket,
    requests: mpsc::UnboundedReceiver<String>,
    commands: mpsc::UnboundedSender<String>,
    cancel: CancellationToken,
    url: String,
    #[cfg(all(target_os = "linux", feature = "spotify"))]
    bridge: Bridge,
}

fn why_stopped(status: Option<std::process::ExitStatus>) -> String {
    match status.and_then(|s| s.code()) {
        Some(soloist::EXIT_EXPIRED) => soloist::Failure::Expired.to_string(),
        Some(code) => format!("Soloist stopped (code {code})"),
        None => "Soloist stopped".into(),
    }
}

/// Lives as long as Soloist does.
async fn supervise(
    mut link: Link,
    mut child: tokio::process::Child,
    inner: Arc<Mutex<Inner>>,
    host: Arc<dyn Host>,
    gate: Arc<Gate>,
    lost: Arc<Notify>,
) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut quality_asked = 0;
    let error = loop {
        tokio::select! {
            () = link.cancel.cancelled() => break None,
            status = child.wait() => break Some(why_stopped(status.ok())),
            Some(request) = link.requests.recv() => {
                if let Err(e) = link.socket.send(Message::Text(request)).await {
                    break Some(format!("Connection to Soloist lost: {e}"));
                }
            }
            message = link.socket.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    let track = react(&text, &inner, &*host, &link.url, &link.commands, &gate).await;
                    if track {
                        quality_asked = 0;
                        #[cfg(all(target_os = "linux", feature = "spotify"))]
                        link.bridge.reset_stats();
                    }
                }
                Some(Ok(_)) => {}
                // Usually Soloist going away: let `wait` say why.
                lost => match tokio::time::timeout(Duration::from_secs(2), child.wait()).await {
                    Ok(status) => break Some(why_stopped(status.ok())),
                    Err(_) => {
                        if let Some(Err(e)) = lost {
                            log::warn!("[spotify] {e}");
                        }
                        break Some("Connection to Soloist lost".into());
                    }
                },
            },
            _ = tick.tick() => {
                if quality_asked < QUALITY_TRIES && lock(&inner).state.playback.lacks_quality() {
                    quality_asked += 1;
                    let _ = link.commands.send(command("get_state", json!({})));
                }
                #[cfg(all(target_os = "linux", feature = "spotify"))]
                {
                    if link.bridge.is_dead() {
                        break Some("PipeWire stopped".into());
                    }
                    let stats = link.bridge.stats();
                    update(&inner, &*host, |i| report_quality(&mut i.state, stats));
                }
            }
        }
    };
    soloist::stop(child).await;
    let was_active = lock(&inner).session.active;
    if was_active {
        host.end().await;
    }
    let by_accident = error.is_some();
    if let Some(e) = &error {
        log::warn!("[spotify] {e}");
    }
    update(&inner, &*host, |i| {
        i.session = Session::default();
        i.state.playback = Playback::default();
        i.state.exact = None;
        i.state.phase = Phase::Stopped;
        i.state.error = error;
    });
    if by_accident {
        lost.notify_one();
    }
}

#[cfg(all(target_os = "linux", feature = "spotify"))]
fn report_quality(state: &mut SpotifyState, stats: BridgeStats) {
    // A quarter of a second, so the silence at the start decides nothing.
    state.exact = (stats.frames > u64::from(bridge::RATE / 4)).then_some(stats.inexact_frames == 0);
    state.lost_frames = stats.lost_frames;
}

/// Applies one message of Soloist. True when the track changed.
async fn react(
    text: &str,
    inner: &Mutex<Inner>,
    host: &dyn Host,
    url: &str,
    commands: &mpsc::UnboundedSender<String>,
    gate: &Gate,
) -> bool {
    let mut action = Action::None;
    let mut volume = None;
    let mut track = false;
    let mut moved = false;
    let mut started = false;
    update(inner, host, |i| {
        let now = now_ms();
        let expected = i.state.playback.position.at(now);
        let was_running = i.state.playback.status.is_running();
        let change = i.state.playback.apply(text);
        started = !was_running && i.state.playback.status.is_running();
        moved = i.state.playback.position.at(now).abs_diff(expected) > JUMP_MS;
        track = change.track;
        if track {
            i.state.exact = None;
        }
        if let Some(e) = change.error {
            log::warn!("[spotify] Soloist: {e}");
            i.state.error = Some(e);
        } else if change.status.is_some_and(Status::is_running) {
            i.state.error = None;
        }
        volume = change.volume.and_then(|v| i.session.on_volume(v));
        if let Some(status) = change.status {
            action = i.session.on_status(status);
        }
    });
    if track || moved || started {
        gate.landed(track);
    }
    if let Some(v) = volume {
        host.volume_requested(v);
    }
    match action {
        Action::None => {}
        Action::Pause => host.pause().await,
        Action::Resume => host.resume().await,
        Action::Begin => {
            if let Err(e) = host.begin(url).await {
                log::error!("[spotify] the audio engine refused the stream: {e}");
                let _ = commands.send(command("pause", json!({})));
                update(inner, host, |i| {
                    let status = i.state.playback.status;
                    i.session.release(status);
                    i.state.error = Some(e);
                });
            }
        }
    }
    track
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeHost {
        calls: Mutex<Vec<String>>,
        refuse: bool,
    }

    impl FakeHost {
        fn log(&self, s: impl Into<String>) {
            lock(&self.calls).push(s.into());
        }
        fn take(&self) -> Vec<String> {
            std::mem::take(&mut lock(&self.calls))
        }
    }

    #[async_trait::async_trait]
    impl Host for FakeHost {
        async fn begin(&self, url: &str) -> Result<(), String> {
            self.log(format!("begin {url}"));
            if self.refuse {
                Err("device_busy".into())
            } else {
                Ok(())
            }
        }
        async fn pause(&self) {
            self.log("pause");
        }
        async fn resume(&self) {
            self.log("resume");
        }
        async fn end(&self) {
            self.log("end");
        }
        fn volume(&self) -> u8 {
            30
        }
        fn volume_requested(&self, percent: u8) {
            self.log(format!("volume {percent}"));
        }
        fn publish(&self, _: &SpotifyState) {}
    }

    #[test]
    fn only_a_complete_setup_is_ready_to_play() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path());
        assert!(lock(&engine.inner).config.enabled);
        assert!(!engine.is_ready_to_play());

        let binary = engine.paths.binary();
        std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
        std::fs::write(&binary, b"").unwrap();
        assert!(!engine.is_ready_to_play());

        lock(&engine.inner).config.key_saved = true;
        assert_eq!(engine.is_ready_to_play(), SUPPORTED);

        lock(&engine.inner).config.enabled = false;
        assert!(!engine.is_ready_to_play());
    }

    struct Rig {
        host: FakeHost,
        inner: Mutex<Inner>,
        commands: mpsc::UnboundedSender<String>,
        sent: mpsc::UnboundedReceiver<String>,
        gate: Gate,
    }

    impl Rig {
        fn new(refuse: bool) -> Self {
            let (commands, sent) = mpsc::unbounded_channel();
            Self {
                host: FakeHost {
                    refuse,
                    ..Default::default()
                },
                inner: Mutex::default(),
                commands,
                sent,
                gate: Gate::default(),
            }
        }
        async fn status(&self, s: &str) -> Vec<String> {
            self.message(&json!({"type":"playback_changed","status":s}).to_string())
                .await
        }
        async fn message(&self, m: &str) -> Vec<String> {
            react(m, &self.inner, &self.host, "u", &self.commands, &self.gate).await;
            self.host.take()
        }
    }

    #[tokio::test]
    async fn the_phone_can_start_pause_and_resume() {
        let r = Rig::new(false);
        assert_eq!(r.status("buffering").await, ["begin u"]);
        assert!(r.status("playing").await.is_empty());
        assert_eq!(r.status("paused").await, ["pause"]);
        assert!(r.status("paused").await.is_empty());
        assert_eq!(r.status("playing").await, ["resume"]);
        assert!(lock(&r.inner).state.active);
    }

    #[tokio::test]
    async fn only_a_new_track_or_position_ends_a_jump() {
        let r = Rig::new(false);
        let at = |ms: u64| {
            json!({"type":"position_sync","position":
                {"position_ms": ms, "timestamp_ms": now_ms(), "speed": 1.0}})
            .to_string()
        };
        r.status("playing").await;
        r.message(&at(5_000)).await;
        let ticket = r.gate.shut(false);
        r.message(&at(5_010)).await;
        r.status("playing").await;
        let wait = Duration::from_millis(100);
        let done = r.gate.open_when_done(ticket);
        assert!(tokio::time::timeout(wait, done).await.is_err());
        r.message(&at(90_000)).await;
        r.gate.open_when_done(ticket).await;
        assert!(r.gate.lets_through());
    }

    #[tokio::test]
    async fn playing_the_loaded_track_again_ends_the_jump() {
        let r = Rig::new(false);
        let ticket = r.gate.shut(false);
        r.status("playing").await;
        let wait = Duration::from_millis(100);
        let done = r.gate.open_when_done(ticket);
        assert!(tokio::time::timeout(wait, done).await.is_ok());
    }

    #[tokio::test]
    async fn a_seek_during_a_pause_rebuilds_the_stream_on_resume() {
        let r = Rig::new(false);
        r.status("playing").await;
        r.status("paused").await;
        lock(&r.inner).session.stale = true;
        assert_eq!(r.status("playing").await, ["begin u"]);
        r.status("paused").await;
        assert_eq!(r.status("playing").await, ["resume"]);
    }

    #[tokio::test]
    async fn another_service_keeps_the_engine_until_soloist_has_stopped() {
        let r = Rig::new(false);
        r.status("playing").await;
        {
            let mut i = lock(&r.inner);
            assert!(i.session.release(Status::Playing));
        }
        // Late reports of the playback that was just asked to pause.
        assert!(r.status("playing").await.is_empty());
        assert!(r.status("paused").await.is_empty());
        assert!(!lock(&r.inner).session.active);
        // A real new start, from the phone, takes the engine again.
        assert_eq!(r.status("playing").await, ["begin u"]);
    }

    #[tokio::test]
    async fn releasing_a_paused_spotify_asks_nothing_of_soloist() {
        let mut s = Session::default();
        s.on_status(Status::Playing);
        s.on_status(Status::Paused);
        assert!(!s.release(Status::Paused));
        assert_eq!(s.on_status(Status::Playing), Action::Begin);
    }

    #[tokio::test]
    async fn a_busy_sound_card_stops_spotify_and_says_why() {
        let mut r = Rig::new(true);
        assert_eq!(r.status("playing").await, ["begin u"]);
        {
            let i = lock(&r.inner);
            assert!(!i.state.active);
            assert_eq!(i.state.error.as_deref(), Some("device_busy"));
        }
        assert!(r.sent.try_recv().unwrap().contains("\"pause\""));
        // No loop: "playing" is ignored until Soloist has paused.
        assert!(r.status("playing").await.is_empty());
    }

    #[tokio::test]
    async fn the_starting_volume_of_soloist_never_reaches_the_speakers() {
        let r = Rig::new(false);
        lock(&r.inner).session.sent_volume = Some(30);
        let v = |n: u8| json!({"type":"volume_changed","volume":n}).to_string();
        assert!(r.message(&v(100)).await.is_empty());
        assert!(r.message(&v(30)).await.is_empty());
        // From now on it is the user, in the Spotify app.
        assert_eq!(r.message(&v(45)).await, ["volume 45"]);
    }

    fn engine(dir: &Path) -> SpotifyEngine {
        let crypto = Arc::new(Crypto::for_test());
        SpotifyEngine::new(
            dir,
            crypto,
            ProxiedHttp::blocked("test"),
            Arc::new(FakeHost::default()),
        )
    }

    #[tokio::test]
    async fn without_soloist_nothing_starts_and_the_reason_is_clear() {
        let dir = tempfile::tempdir().unwrap();
        let e = engine(dir.path());
        assert_eq!(e.state().phase, Phase::Missing);
        assert!(e.start().await.is_err());
        assert!(e.next().await.is_err());
        // Giving the engine up must always be safe: TIDAL and Deezer call it.
        e.release().await;
        assert!(!e.is_active());
        assert!(e.play("not a link").await.is_err());
    }

    #[cfg(all(target_os = "linux", feature = "spotify"))]
    #[tokio::test]
    async fn an_album_starts_at_a_track_or_the_track_plays_alone() {
        const ID: &str = "2up3OPMp9Tb4dAKM2erWXQ";
        let (album, track) = (format!("spotify:album:{ID}"), format!("spotify:track:{ID}"));
        let dir = tempfile::tempdir().unwrap();
        let fake = webapi::tests::Fake::start().await;
        let api = fake.connected(dir.path(), 3600);
        let e = engine(dir.path());
        let (commands, mut sent) = mpsc::unbounded_channel();
        *e.running.lock().await = Some(Running {
            commands,
            cancel: CancellationToken::new(),
            task: tokio::spawn(std::future::pending()),
        });
        {
            let mut i = lock(&e.inner);
            i.state.playback.logged_in = true;
            i.state.device_name = "dsone".into();
        }
        let here = json!({"devices": [{"id": "d", "name": "dsone", "is_active": true}]});

        // Asked of Spotify, not of Soloist; the old track stays silent.
        fake.answer(200, "", &here).answer(204, "", "");
        assert_eq!(e.play_within(&api, &track, &album).await, Ok(None));
        assert_eq!(fake.requests().len(), 2);
        assert!(sent.try_recv().is_err());
        assert!(e.gate.is_shut());
        e.gate.landed(true);
        e.gate.reset();

        // Refused, or this device is not there: the track, and why.
        fake.answer(200, "", &here)
            .answer(403, "", json!({"error": {"message": "Restriction"}}));
        let why = e.play_within(&api, &track, &album).await.unwrap();
        assert_eq!(why.as_deref(), Some("Spotify refused: Restriction"));
        assert!(sent.try_recv().unwrap().contains(&track));
        fake.answer(200, "", json!({"devices": []}));
        let why = e.play_within(&api, &track, &album).await.unwrap();
        assert!(why.unwrap().contains("does not list this device"));
        assert!(sent.try_recv().unwrap().contains(&track));

        // TIDAL or Deezer started during the question: Spotify stays out.
        fake.answer(200, "", &here);
        let (answer, ()) = tokio::join!(e.play_within(&api, &track, &album), async {
            tokio::task::yield_now().await;
            e.release().await;
        });
        assert_eq!(answer, Ok(None));
        assert!(!sent.try_recv().is_ok_and(|c| c.contains(&track)));
        assert!(fake.requests().last().unwrap().starts_with("GET "));
    }

    #[cfg(unix)]
    #[test]
    fn a_retired_version_is_told_apart_from_a_crash() {
        use std::os::unix::process::ExitStatusExt;
        let exit = |raw| why_stopped(Some(std::process::ExitStatus::from_raw(raw)));
        assert_eq!(exit(10 << 8), soloist::Failure::Expired.to_string());
        assert_eq!(exit(3 << 8), "Soloist stopped (code 3)");
        assert_eq!(exit(9), "Soloist stopped");
    }

    #[tokio::test]
    async fn starting_it_again_gives_all_the_tries_back() {
        let dir = tempfile::tempdir().unwrap();
        let e = engine(dir.path());
        while lock(&e.inner).restarts.next_wait().is_some() {}
        let _ = e.start().await;
        assert!(lock(&e.inner).restarts.next_wait().is_some());
    }

    #[cfg(not(feature = "spotify"))]
    #[tokio::test]
    async fn left_out_of_the_build_it_does_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let e = engine(dir.path());
        e.paths.prepare().unwrap();
        std::fs::write(e.paths.binary(), "#!/bin/sh").unwrap();
        lock(&e.inner).config.key_saved = true;
        assert!(!e.state().supported && !e.is_ready_to_play());
        e.autostart().await;
        for done in [e.start().await, e.install().await, e.save_key("k").await] {
            assert_eq!(done, Err(ABSENT.to_string()));
        }
        assert!(e.state().version.is_none());
    }

    #[tokio::test]
    async fn it_comes_back_only_when_wanted_and_not_expired() {
        let dir = tempfile::tempdir().unwrap();
        let e = engine(dir.path());
        assert!(!e.may_restart());
        let _ = e.start().await;
        assert!(e.may_restart());
        lock(&e.inner).state.error = Some(soloist::Failure::Expired.to_string());
        assert!(!e.may_restart());
        lock(&e.inner).state.error = None;
        e.stop().await;
        assert!(!e.may_restart());
        assert!(e.start_if_wanted().await.is_err());
    }

    #[test]
    fn the_configuration_survives_a_restart_encrypted_and_apart() {
        let dir = tempfile::tempdir().unwrap();
        let e = engine(dir.path());
        lock(&e.inner).config.device_name = "Salon".into();
        lock(&e.inner).config.key_saved = true;
        e.save_config().unwrap();
        let raw = std::fs::read(dir.path().join("services/spotify/config.json")).unwrap();
        assert!(crate::crypto::is_encrypted(&raw));
        assert_eq!(engine(dir.path()).state().device_name, "Salon");
        // Nothing outside this service's own folder.
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["services"]);
    }
}
