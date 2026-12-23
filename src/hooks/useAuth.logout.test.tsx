import { describe, it, expect, vi, beforeEach } from "vitest";
import { renderHook, act } from "@testing-library/react";
import { Provider, createStore } from "jotai";
import React from "react";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("../api/tidal", () => ({
  clearCache: vi.fn(),
  getPlaylistFolders: vi.fn(),
  normalizePlaylistFolders: vi.fn(),
}));

import { useAuth } from "./useAuth";
import { usePlaySource } from "./usePlaySource";
import { ToastProvider } from "../contexts/ToastContext";
import { invoke } from "@tauri-apps/api/core";
import {
  contextSourceAtom,
  currentTrackAtom,
  historyAtom,
  isPlayingAtom,
  manualQueueAtom,
  playerServiceAtom,
  serviceQueues,
  originalQueueAtom,
  queueAtom,
} from "../atoms/playback";
import { parkedTrackAtom } from "../atoms/spotify";
import { useDeezer } from "./useDeezer";
import type { TrackPage } from "../lib/trackSources";
import type { Provider as Service, Track } from "../types";
import { userNameAtom, currentUserAvatarAtom } from "../atoms/auth";
import {
  favoriteAlbumIdsAtom,
  favoriteMixIdsAtom,
  favoriteVideoIdsAtom,
} from "../atoms/favorites";
import { currentViewAtom } from "../atoms/navigation";
import { allFoldersFetchedAtom } from "../atoms/playlists";

describe("useAuth logout", () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it("clears cross-account state and localStorage on logout", async () => {
    const store = createStore();
    store.set(userNameAtom, "Alice");
    store.set(currentUserAvatarAtom, "https://img/avatar.jpg");
    store.set(favoriteAlbumIdsAtom, new Set([1, 2, 3]));
    store.set(favoriteMixIdsAtom, new Set(["m1"]));
    store.set(favoriteVideoIdsAtom, new Set([4]));
    store.set(currentViewAtom, { type: "playlist", id: "p1" } as never);
    store.set(allFoldersFetchedAtom, true);
    localStorage.setItem(
      "sone.svc.tidal.search-history",
      JSON.stringify(["queen"]),
    );

    const wrapper = ({ children }: { children: React.ReactNode }) => (
      <Provider store={store}>{children}</Provider>
    );
    const { result } = renderHook(() => useAuth(), { wrapper });

    await act(async () => {
      await result.current.logout();
    });

    expect(store.get(userNameAtom)).toBe("TIDAL User");
    expect(store.get(currentUserAvatarAtom)).toBeNull();
    expect(store.get(favoriteAlbumIdsAtom).size).toBe(0);
    expect(store.get(favoriteMixIdsAtom).size).toBe(0);
    expect(store.get(favoriteVideoIdsAtom).size).toBe(0);
    expect(store.get(currentViewAtom)).toEqual({ type: "home" });
    expect(store.get(allFoldersFetchedAtom)).toBe(false);
    expect(localStorage.getItem("sone.svc.tidal.search-history")).toBe("[]");
  });

  it("stops a paged source from appending after logout", async () => {
    const store = createStore();
    const wrapper = ({ children }: { children: React.ReactNode }) => (
      <Provider store={store}>
        <ToastProvider>{children}</ToastProvider>
      </Provider>
    );
    const { result } = renderHook(
      () => ({ auth: useAuth(), play: usePlaySource() }),
      { wrapper },
    );
    const mk = (id: number) =>
      ({ id, title: `T${id}`, duration: 100 }) as unknown as Track;
    const range = (from: number, to: number) =>
      Array.from({ length: to - from + 1 }, (_, i) => mk(from + i));
    let resolvePage!: (p: TrackPage) => void;
    const page = new Promise<TrackPage>((r) => (resolvePage = r));

    await act(async () => {
      await result.current.play({
        meta: { type: "playlist", id: "p1", name: "P" },
        loaded: range(1, 50),
        fetchPage: () => page,
      });
    });
    expect(store.get(queueAtom)).toHaveLength(49);

    await act(async () => {
      await result.current.auth.logout();
    });
    await act(async () => {
      resolvePage({ items: range(51, 60), hasMore: false });
      await page;
    });
    expect(store.get(queueAtom)).toHaveLength(0);
  });
});

describe("signing out of one service", () => {
  const mk = (id: number, provider?: Service) =>
    ({ id, title: `T${id}`, duration: 100, provider }) as unknown as Track;
  const tidal = mk(1);
  const deezer = mk(1, "deezer");
  const spotify = mk(1, "spotify");
  const ids = (tracks: Track[] | null) => (tracks ?? []).map((t) => t.provider);

  function setup(current: Track) {
    const store = createStore();
    store.set(currentTrackAtom, current);
    store.set(isPlayingAtom, true);
    store.set(
      playerServiceAtom,
      current.provider === "deezer" ? "deezer" : "tidal",
    );
    for (const [service, own] of [
      ["tidal", tidal],
      ["deezer", deezer],
    ] as const) {
      const q = serviceQueues[service];
      for (const a of [q.queue, q.manualQueue, q.history]) store.set(a, [own]);
      store.set(q.originalQueue, [own]);
    }
    const wrapper = ({ children }: { children: React.ReactNode }) => (
      <Provider store={store}>{children}</Provider>
    );
    const { result } = renderHook(
      () => ({ tidal: useAuth(), deezer: useDeezer() }),
      { wrapper },
    );
    return { store, result };
  }
  const stopped = () =>
    vi.mocked(invoke).mock.calls.some(([command]) => command === "stop_track");

  beforeEach(() => {
    localStorage.clear();
    vi.mocked(invoke).mockClear();
  });

  it.each([
    ["tidal", deezer, "deezer"],
    ["deezer", tidal, undefined],
  ] as const)(
    "%s: another service keeps playing, with its tracks",
    async (service, playing, left) => {
      const { store, result } = setup(playing);
      store.set(currentViewAtom, {
        type: "album",
        albumId: 4,
        provider: playing.provider,
      });
      await act(() => result.current[service].logout());

      expect(stopped()).toBe(false);
      expect(store.get(currentTrackAtom)).toBe(playing);
      expect(store.get(isPlayingAtom)).toBe(true);
      for (const a of [queueAtom, manualQueueAtom, historyAtom])
        expect(ids(store.get(a))).toEqual([left]);
      expect(ids(store.get(originalQueueAtom))).toEqual([left]);
      const gone = serviceQueues[service];
      for (const a of [gone.queue, gone.manualQueue, gone.history])
        expect(store.get(a)).toEqual([]);
      expect(store.get(currentViewAtom).type).toBe("album");
    },
  );

  it.each([
    ["tidal", tidal],
    ["deezer", deezer],
  ] as const)("%s: stops when it is what plays", async (service, playing) => {
    const { store, result } = setup(playing);
    await act(() => result.current[service].logout());
    expect(stopped()).toBe(true);
    expect(store.get(currentTrackAtom)).toBeNull();
    expect(store.get(isPlayingAtom)).toBe(false);
    // The queue of the other service takes the place, without playing.
    expect(store.get(playerServiceAtom)).not.toBe(service);
    expect(store.get(queueAtom)).toHaveLength(1);
  });

  it("does not bring a parked track back once Spotify stops", async () => {
    const { store, result } = setup(spotify);
    store.set(parkedTrackAtom, tidal);
    await act(() => result.current.tidal.logout());
    expect(stopped()).toBe(false);
    expect(store.get(currentTrackAtom)).toBe(spotify);
    expect(store.get(parkedTrackAtom)).toBeNull();
  });

  it("leaves the paging of another service's source running", async () => {
    const { store, result } = setup(deezer);
    const source = {
      type: "playlist",
      id: 9,
      name: "D",
      tracks: [{ ...deezer, _qid: "q1" }],
    };
    store.set(contextSourceAtom, source);
    const { epoch } = serviceQueues.deezer;
    const before = store.get(epoch);
    await act(() => result.current.tidal.logout());
    expect(store.get(epoch)).toBe(before);
    expect(store.get(contextSourceAtom)).toEqual(source);
  });

  it("keeps the volume, and the searches made on other services", async () => {
    localStorage.setItem("sone.volume.v1", "0.4");
    localStorage.setItem("sone.search-history", '["before the split"]');
    localStorage.setItem("sone.svc.deezer.search-history", '["air"]');
    const { result } = setup(deezer);
    await act(() => result.current.tidal.logout());
    expect(localStorage.getItem("sone.volume.v1")).toBe("0.4");
    expect(localStorage.getItem("sone.svc.deezer.search-history")).toBe(
      '["air"]',
    );
    expect(localStorage.getItem("sone.search-history")).not.toBeNull();
  });
});
