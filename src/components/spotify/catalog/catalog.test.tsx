import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { createStore, Provider } from "jotai";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CatalogEntry, CatalogPage } from "../../../api/spotifyCatalog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { currentViewAtom } from "../../../atoms/navigation";
import { EMPTY_SPOTIFY_STATE, spotifyStateAtom } from "../../../atoms/spotify";
import { ToastProvider } from "../../../contexts/ToastContext";
import type { AppView } from "../../../types";
import SpotifyPage from "../SpotifyPage";

type Args = Record<string, unknown> | undefined;
const answers: Record<string, (args: Args) => unknown> = {};
const calls: [string, Args][] = [];

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (command: string, args: Args) => {
    calls.push([command, args]);
    if (!answers[command]) throw new Error(`not expected: ${command}`);
    return answers[command](args);
  }),
}));
vi.mock("@tauri-apps/plugin-opener", () => ({
  openUrl: vi.fn(async () => {}),
}));

const ID = "2up3OPMp9Tb4dAKM2erWXQ";
const entry = (
  kind: string,
  name: string,
  over: Partial<CatalogEntry> = {},
): CatalogEntry => ({
  uri: `spotify:${kind}:${name}`,
  id: ID,
  kind,
  name,
  artists: [],
  album: null,
  cover: "https://i.scdn.co/image/x",
  link: `https://open.spotify.com/${kind}/${ID}`,
  durationMs: 61_000,
  explicit: false,
  playable: true,
  owner: null,
  total: null,
  year: null,
  ...over,
});
const page = (
  items: CatalogEntry[],
  next: string | null = null,
): CatalogPage => ({ items, total: items.length, next });

const connection = (over = {}) => ({
  connected: true,
  clientId: "",
  consentNeeded: false,
  redirectUri: "http://127.0.0.1:43827/callback",
  ...over,
});
const failure = (kind: string, message: string) => () => {
  throw { kind, message };
};
const sent = (command: string) =>
  calls.filter(([c]) => c === command).map(([, a]) => a);

function show(view: AppView = { type: "spotify" }) {
  const store = createStore();
  store.set(currentViewAtom, view);
  store.set(spotifyStateAtom, {
    ...EMPTY_SPOTIFY_STATE,
    supported: true,
    phase: "running",
    playback: { ...EMPTY_SPOTIFY_STATE.playback, loggedIn: true },
  });
  render(
    <Provider store={store}>
      <ToastProvider>
        <SpotifyPage />
      </ToastProvider>
    </Provider>,
  );
  return store;
}

beforeEach(() => {
  calls.length = 0;
  for (const k of Object.keys(answers)) delete answers[k];
  Object.assign(answers, {
    spotify_catalog_connection: () => connection(),
    spotify_catalog_saved: () => page([entry("playlist", "Mix")]),
    spotify_catalog_contains: (a: Args) =>
      (a!.uris as string[]).map(() => false),
    spotify_play: () => undefined,
  });
});
afterEach(() => {
  cleanup();
  // Whatever the test did, nothing but Spotify's commands was called.
  expect(calls.filter(([c]) => !c.startsWith("spotify_"))).toEqual([]);
});

describe("connecting the library", () => {
  beforeEach(() => {
    answers.spotify_catalog_connection = () => connection({ connected: false });
  });

  it("is optional: links still play without it", async () => {
    show();
    await screen.findByText("Connect your library");
    fireEvent.change(screen.getByLabelText("Spotify link"), {
      target: { value: "spotify:album:x" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    await waitFor(() =>
      expect(sent("spotify_play")).toEqual([{ uri: "spotify:album:x" }]),
    );
    expect(sent("spotify_catalog_saved")).toEqual([]);
  });

  it("shows the redirect URI, then the library", async () => {
    answers.spotify_catalog_connect = () => connection();
    show();
    await screen.findByText("http://127.0.0.1:43827/callback");
    fireEvent.change(screen.getByLabelText("Client ID"), {
      target: { value: " abc " },
    });
    fireEvent.click(screen.getByText("Connect"));
    await screen.findByText("Mix");
    expect(sent("spotify_catalog_connect")).toEqual([{ clientId: "abc" }]);
  });

  it("says why it failed, and keeps quiet about a cancellation", async () => {
    answers.spotify_catalog_connect = failure("Declined", "You said no");
    show();
    fireEvent.change(await screen.findByLabelText("Client ID"), {
      target: { value: "abc" },
    });
    fireEvent.click(screen.getByText("Connect"));
    expect((await screen.findByRole("alert")).textContent).toBe("You said no");
    answers.spotify_catalog_connect = failure("Cancelled", "cancelled");
    fireEvent.click(screen.getByText("Connect"));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  });
});

describe("the catalogue", () => {
  it("plays a whole playlist from its card, and opens it", async () => {
    const store = show();
    fireEvent.click(await screen.findByLabelText("Play Mix"));
    expect(sent("spotify_play")).toEqual([{ uri: "spotify:playlist:Mix" }]);
    fireEvent.click(screen.getByText("Mix"));
    await waitFor(() =>
      expect(store.get(currentViewAtom)).toMatchObject({
        type: "spotify",
        page: { kind: "playlist", id: ID },
      }),
    );
  });

  it("searches once per submit and continues one kind alone", async () => {
    answers.spotify_catalog_search = (a) =>
      a!.cursor
        ? [page([entry("track", "Second")])]
        : [
            page([entry("track", "First")], "10"),
            page([entry("album", "LP")]),
            page([]),
            page([]),
          ];
    show();
    const box = await screen.findByLabelText("Search Spotify");
    fireEvent.change(box, { target: { value: "abc" } });
    expect(sent("spotify_catalog_search")).toEqual([]);
    fireEvent.submit(box);
    await screen.findByText("First");
    expect(screen.queryByText("Artists")).toBeNull();
    fireEvent.click(screen.getByText("Show more"));
    await screen.findByText("Second");
    screen.getByText("First");
    expect(sent("spotify_catalog_search")).toEqual([
      {
        query: "abc",
        kinds: ["track", "album", "artist", "playlist"],
        cursor: null,
      },
      { query: "abc", kinds: ["track"], cursor: "10" },
    ]);
  });

  it("explains an exhausted quota and asks again only on request", async () => {
    answers.spotify_catalog_saved = failure("Quota", "Limit reached");
    show();
    await screen.findByText("Limit reached");
    expect(sent("spotify_catalog_saved")).toHaveLength(1);
    answers.spotify_catalog_saved = () => page([entry("playlist", "Mix")]);
    fireEvent.click(screen.getByText("Try again"));
    await screen.findByText("Mix");
  });

  it("goes back to the connect step when permission has run out", async () => {
    answers.spotify_catalog_saved = () => {
      answers.spotify_catalog_connection = () =>
        connection({ connected: false, consentNeeded: true });
      return failure("ConsentNeeded", "again")();
    };
    show();
    await screen.findByText(/needs your permission again/);
  });
});

describe("a page of the catalogue", () => {
  const album: AppView = { type: "spotify", page: { kind: "album", id: ID } };

  it("plays the album or one track, and saves", async () => {
    answers.spotify_catalog_collection = () => ({
      entry: entry("album", "LP"),
      tracks: page([
        entry("track", "One"),
        entry("track", "Gone", { playable: false }),
      ]),
    });
    answers.spotify_catalog_set_saved = () => undefined;
    show(album);
    fireEvent.click(await screen.findByText("Play"));
    fireEvent.click(screen.getByLabelText("Play One"));
    expect(sent("spotify_play")).toEqual([
      { uri: "spotify:album:LP" },
      { uri: "spotify:track:One", context: "spotify:album:LP" },
    ]);
    expect(screen.getByLabelText<HTMLButtonElement>("Play Gone").disabled).toBe(
      true,
    );
    fireEvent.click(
      await screen.findByLabelText("Save One to your Spotify library"),
    );
    await screen.findByLabelText("Remove One from your Spotify library");
    expect(sent("spotify_catalog_set_saved")).toEqual([
      { uri: "spotify:track:One", saved: true },
    ]);
    await screen.findByText("Added to Liked Songs");
  });

  it("says why when only the track can play", async () => {
    answers.spotify_catalog_collection = () => ({
      entry: entry("playlist", "Mix"),
      tracks: page([entry("track", "One")]),
    });
    answers.spotify_play = () => "Spotify said no";
    show({ type: "spotify", page: { kind: "playlist", id: ID } });
    fireEvent.click(await screen.findByLabelText("Play One"));
    await screen.findByText("Playing this track only. Spotify said no");
  });

  it("leads back to Spotify in the words it allows", async () => {
    answers.spotify_catalog_collection = () => ({
      entry: entry("album", "LP"),
      tracks: page([entry("track", "One")]),
    });
    show(album);
    fireEvent.click(await screen.findByText("Listen on Spotify"));
    expect(openUrl).toHaveBeenCalledWith(
      `https://open.spotify.com/album/${ID}`,
    );
    screen.getByLabelText("Listen on Spotify: One");
  });

  it("undoes a " + " Spotify refused", async () => {
    answers.spotify_catalog_collection = () => ({
      entry: entry("album", "LP"),
      tracks: page([]),
    });
    answers.spotify_catalog_set_saved = failure("Server", "Trouble");
    show(album);
    fireEvent.click(
      await screen.findByLabelText("Save LP to your Spotify library"),
    );
    await screen.findByText("Trouble");
    screen.getByLabelText("Save LP to your Spotify library");
  });

  it("still plays a playlist whose tracks are not shared", async () => {
    answers.spotify_catalog_collection = () => ({
      entry: entry("playlist", "Theirs"),
      tracks: null,
    });
    show({ type: "spotify", page: { kind: "playlist", id: ID } });
    await screen.findByText(/does not share the list/);
    fireEvent.click(screen.getByText("Play"));
    expect(sent("spotify_play")).toEqual([{ uri: "spotify:playlist:Theirs" }]);
  });

  it("shows an artist with the albums", async () => {
    answers.spotify_catalog_artist = () => entry("artist", "Band");
    answers.spotify_catalog_artist_albums = () => page([entry("album", "LP")]);
    show({ type: "spotify", page: { kind: "artist", id: ID } });
    await screen.findByText("Band");
    screen.getByText("LP");
  });
});
