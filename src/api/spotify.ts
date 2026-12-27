import { invoke } from "@tauri-apps/api/core";

export interface SpotifyNamed {
  uri: string;
  name: string;
}

export interface SpotifyItem {
  uri: string;
  /** "track" | "episode" | "ad" | … */
  kind: string;
  name: string;
  artists: SpotifyNamed[];
  album: SpotifyNamed | null;
  cover: string | null;
  durationMs: number;
  explicit: boolean;
}

export type SpotifyStatus = "idle" | "playing" | "paused" | "buffering";

export interface SpotifyPlayback {
  loggedIn: boolean;
  isActive: boolean;
  status: SpotifyStatus;
  item: SpotifyItem | null;
  context: SpotifyNamed | null;
  position: { positionMs: number; timestampMs: number; speed: number };
  quality: { tier: string; bitDepth: number | null };
  volume: number | null;
  shuffle: boolean;
  /** "off" | "context" | "track" */
  repeat: string;
  upcoming: SpotifyItem[];
}

/** "missing": Soloist is not installed. */
export type SpotifyPhase =
  | "missing"
  | "needsKey"
  | "stopped"
  | "starting"
  | "running";

/** Payload of the `spotify-state` event. */
export interface SpotifyState {
  supported: boolean;
  phase: SpotifyPhase;
  version: string | null;
  /** Days before Spotify retires the installed version. */
  daysLeft: number | null;
  deviceName: string;
  enabled: boolean;
  error: string | null;
  /** Spotify is what the audio engine is playing. */
  active: boolean;
  playback: SpotifyPlayback;
  /** Every sample of this track was an exact 24-bit value; null = not known. */
  exact: boolean | null;
  lostFrames: number;
}

export const spotifyGetState = () => invoke<SpotifyState>("spotify_get_state");
export const spotifyInstall = () => invoke<void>("spotify_install");
export const spotifySaveKey = (key: string) =>
  invoke<void>("spotify_save_key", { key });
export const spotifySetEnabled = (enabled: boolean) =>
  invoke<void>("spotify_set_enabled", { enabled });
export const spotifyStart = () => invoke<void>("spotify_start");
/** With `context`, that album or playlist from this track on. Resolves to the
 *  reason when only the track plays. */
export const spotifyPlay = (uri: string, context?: string) =>
  invoke<string | null>("spotify_play", { uri, context });
/** The same thing on Spotify; null for a local file or an advertisement. */
export const spotifyLink = (uri: string) => {
  const [, kind, id] = /^spotify:(\w+):(\w{22})$/.exec(uri) ?? [];
  return id ? `https://open.spotify.com/${kind}/${id}` : null;
};
export const spotifyResume = () => invoke<void>("spotify_resume");
export const spotifyRelease = () => invoke<void>("spotify_release");
export const spotifyNext = () => invoke<void>("spotify_next");
export const spotifyPrevious = () => invoke<void>("spotify_previous");
export const spotifySetShuffle = (enabled: boolean) =>
  invoke<void>("spotify_set_shuffle", { enabled });
export const spotifySetRepeat = (mode: number) =>
  invoke<void>("spotify_set_repeat", { mode });
