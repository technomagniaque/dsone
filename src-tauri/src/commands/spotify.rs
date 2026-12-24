//! Tauri commands for Spotify (through Soloist), and the bridge between its
//! engine and the rest of dsone.
//!
//! The interface follows the `spotify-state` event (a whole `SpotifyState`)
//! and `spotify-volume` (0-100, chosen in the Spotify app).

use std::sync::atomic::Ordering;

use tauri::{AppHandle, Emitter, Manager, State};

use crate::spotify::{Host, SpotifyState};
use crate::{AppState, SoneError};

pub struct AppHost(pub AppHandle);

impl AppHost {
    async fn pause_player(state: &AppState) {
        let player = state.audio_player.clone();
        let _ = tokio::task::spawn_blocking(move || player.pause()).await;
    }

    async fn on_player<F>(&self, f: F) -> Result<(), String>
    where
        F: FnOnce(&crate::audio::AudioPlayer) -> Result<(), String> + Send + 'static,
    {
        let player = self.0.state::<AppState>().audio_player.clone();
        tokio::task::spawn_blocking(move || f(&player))
            .await
            .map_err(|e| e.to_string())?
    }
}

#[async_trait::async_trait]
impl Host for AppHost {
    async fn begin(&self, url: &str) -> Result<(), String> {
        {
            let state = self.0.state::<AppState>();
            // Close what TIDAL or Deezer was reporting: Spotify plays never
            // reach them, nor the scrobblers.
            super::playback::finish_reports(state.inner()).await;
            // No ReplayGain for this stream: unity, also if the user toggles
            // normalization meanwhile.
            let none = f64::NAN.to_bits();
            state.last_replay_gain.store(none, Ordering::Relaxed);
            state.last_peak_amplitude.store(none, Ordering::Relaxed);
        }
        let url = url.to_string();
        self.on_player(move |p| {
            p.set_normalization_gain(1.0)?;
            p.play_url(&url, None)
        })
        .await
    }

    async fn pause(&self) {
        if let Err(e) = self.on_player(|p| p.pause()).await {
            log::warn!("[spotify] pause: {e}");
        }
    }

    async fn resume(&self) {
        if let Err(e) = self.on_player(|p| p.resume()).await {
            log::warn!("[spotify] resume: {e}");
        }
    }

    async fn end(&self) {
        if let Err(e) = self.on_player(|p| p.stop()).await {
            log::warn!("[spotify] stop: {e}");
        }
    }

    fn volume(&self) -> u8 {
        let state = self.0.state::<AppState>();
        let level = state.load_settings().unwrap_or_default().volume;
        to_percent(level)
    }

    fn volume_requested(&self, percent: u8) {
        let _ = self.0.emit("spotify-volume", percent);
    }

    fn publish(&self, state: &SpotifyState) {
        let _ = self.0.emit("spotify-state", state);
    }
}

pub(crate) fn to_percent(level: f32) -> u8 {
    (level.clamp(0.0, 1.0) * 100.0).round() as u8
}

/// Spotify's stream never ends, so nothing can be prepared to follow it.
pub(crate) fn refuse_while_playing(state: &AppState) -> Result<(), SoneError> {
    if state.spotify.is_active() {
        return Err(SoneError::Audio("Spotify is playing".into()));
    }
    Ok(())
}

fn failed(e: String) -> SoneError {
    SoneError::Audio(e)
}

#[tauri::command]
pub fn spotify_get_state(state: State<'_, AppState>) -> SpotifyState {
    state.spotify.state()
}

/// Downloads Soloist from Spotify, or its newer build.
#[tauri::command]
pub async fn spotify_install(state: State<'_, AppState>) -> Result<(), SoneError> {
    state.spotify.install().await.map_err(SoneError::Network)
}

/// Saves the user's own Soloist key. It goes straight to Soloist and is never
/// logged or stored by dsone.
#[tauri::command]
pub async fn spotify_save_key(state: State<'_, AppState>, key: String) -> Result<(), SoneError> {
    state
        .spotify
        .save_key(&key)
        .await
        .map_err(SoneError::NotConfigured)?;
    state.spotify.start().await.map_err(failed)
}

#[tauri::command]
pub async fn spotify_set_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), SoneError> {
    state.spotify.set_enabled(enabled).await.map_err(failed)
}

#[tauri::command]
pub async fn spotify_start(state: State<'_, AppState>) -> Result<(), SoneError> {
    state.spotify.start().await.map_err(failed)
}

/// Plays a Spotify link or URI: track, album, playlist, episode. With
/// `context`, that album or playlist from this track on; the answer, if any,
/// says why only the track plays.
#[tauri::command]
pub async fn spotify_play(
    state: State<'_, AppState>,
    uri: String,
    context: Option<String>,
) -> Result<Option<String>, SoneError> {
    let done = match context {
        Some(context) => {
            let api = &state.spotify_catalog;
            state.spotify.play_within(api, &uri, &context).await
        }
        None => state.spotify.play(&uri).await.map(|()| None),
    };
    done.map_err(failed)
}

/// Continues Spotify where it was, taking over from TIDAL or Deezer.
#[tauri::command]
pub async fn spotify_resume(state: State<'_, AppState>) -> Result<(), SoneError> {
    state.spotify.resume().await.map_err(failed)
}

/// Pauses Spotify and lets go of the audio engine, before another service
/// plays.
#[tauri::command]
pub async fn spotify_release(state: State<'_, AppState>) -> Result<(), SoneError> {
    if state.spotify.is_active() {
        AppHost::pause_player(&state).await;
        state.spotify.release().await;
    }
    Ok(())
}

#[tauri::command]
pub async fn spotify_next(state: State<'_, AppState>) -> Result<(), SoneError> {
    state.spotify.next().await.map_err(failed)
}

#[tauri::command]
pub async fn spotify_previous(state: State<'_, AppState>) -> Result<(), SoneError> {
    state.spotify.previous().await.map_err(failed)
}

#[tauri::command]
pub async fn spotify_set_shuffle(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), SoneError> {
    state.spotify.set_shuffle(enabled).await.map_err(failed)
}

#[tauri::command]
pub async fn spotify_set_repeat(state: State<'_, AppState>, mode: u8) -> Result<(), SoneError> {
    state.spotify.set_repeat(mode).await.map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::to_percent;

    #[test]
    fn volume_is_a_whole_percentage() {
        assert_eq!(to_percent(0.0), 0);
        assert_eq!(to_percent(0.555), 56);
        assert_eq!(to_percent(1.0), 100);
        assert_eq!(to_percent(7.0), 100);
        assert_eq!(to_percent(f32::NAN), 0);
    }
}
