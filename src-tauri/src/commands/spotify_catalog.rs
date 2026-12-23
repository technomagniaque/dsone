//! Tauri commands for Spotify's catalogue and the user's library. Playing is
//! `spotify_play`, with the URIs these return.

use tauri::State;

use crate::spotify::webapi::model::{Collection, Entry, Page};
use crate::spotify::webapi::{Connection, Error, Kind};
use crate::AppState;

type Answer<T> = Result<T, Error>;

#[tauri::command]
pub fn spotify_catalog_connection(state: State<'_, AppState>) -> Connection {
    state.spotify_catalog.connection()
}

/// Opens Spotify's page in the browser and waits for the user's answer.
#[tauri::command]
pub async fn spotify_catalog_connect(
    state: State<'_, AppState>,
    client_id: String,
) -> Answer<Connection> {
    state
        .spotify_catalog
        .connect(&client_id, |url| {
            tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| e.to_string())
        })
        .await?;
    Ok(state.spotify_catalog.connection())
}

#[tauri::command]
pub fn spotify_catalog_cancel(state: State<'_, AppState>) {
    state.spotify_catalog.cancel_login();
}

#[tauri::command]
pub async fn spotify_catalog_disconnect(state: State<'_, AppState>) -> Answer<Connection> {
    state.spotify_catalog.disconnect().await?;
    Ok(state.spotify_catalog.connection())
}

#[tauri::command]
pub async fn spotify_catalog_search(
    state: State<'_, AppState>,
    query: String,
    kinds: Vec<Kind>,
    cursor: Option<String>,
) -> Answer<Vec<Page>> {
    state
        .spotify_catalog
        .search(&query, &kinds, cursor.as_deref())
        .await
}

#[tauri::command]
pub async fn spotify_catalog_collection(
    state: State<'_, AppState>,
    kind: Kind,
    id: String,
) -> Answer<Collection> {
    state.spotify_catalog.collection(kind, &id).await
}

#[tauri::command]
pub async fn spotify_catalog_tracks(
    state: State<'_, AppState>,
    kind: Kind,
    id: String,
    cursor: Option<String>,
) -> Answer<Page> {
    state
        .spotify_catalog
        .tracks(kind, &id, cursor.as_deref())
        .await
}

#[tauri::command]
pub async fn spotify_catalog_artist(state: State<'_, AppState>, id: String) -> Answer<Entry> {
    state.spotify_catalog.artist(&id).await
}

#[tauri::command]
pub async fn spotify_catalog_artist_albums(
    state: State<'_, AppState>,
    id: String,
    cursor: Option<String>,
) -> Answer<Page> {
    state
        .spotify_catalog
        .artist_albums(&id, cursor.as_deref())
        .await
}

/// The user's playlists, saved tracks, saved albums or followed artists.
#[tauri::command]
pub async fn spotify_catalog_saved(
    state: State<'_, AppState>,
    kind: Kind,
    cursor: Option<String>,
) -> Answer<Page> {
    state.spotify_catalog.saved(kind, cursor.as_deref()).await
}

#[tauri::command]
pub async fn spotify_catalog_contains(
    state: State<'_, AppState>,
    uris: Vec<String>,
) -> Answer<Vec<bool>> {
    state.spotify_catalog.contains(&uris).await
}

#[tauri::command]
pub async fn spotify_catalog_set_saved(
    state: State<'_, AppState>,
    uri: String,
    saved: bool,
) -> Answer<()> {
    state.spotify_catalog.set_saved(&uri, saved).await
}
