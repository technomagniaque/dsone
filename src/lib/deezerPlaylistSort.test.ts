import { beforeEach, describe, expect, it, vi } from "vitest";
import { createStore } from "jotai";
import {
  parseDeezerDate,
  recordDeezerPlaylistPlay,
  sortDeezerPlaylists,
} from "./deezerPlaylistSort";
import { deezerPlaylistPlayedAtAtom } from "../atoms/deezer";
import { contextSourceAtom, playbackSourceAtom } from "../atoms/playback";
import type { PlaybackSource, Playlist, Track } from "../types";

const pl = (uuid: string, title: string, lastUpdated?: string): Playlist =>
  ({ uuid, title, lastUpdated, provider: "deezer" }) as Playlist;

const ids = (list: Playlist[]) => list.map((p) => p.uuid);

describe("sortDeezerPlaylists", () => {
  const list = [
    pl("none-z", "Zebra"),
    pl("old", "Bravo", "2024-01-02 03:04:05"),
    pl("bad", "Mango", "not a date"),
    pl("new", "Alpha", "2026-12-01 10:00:00"),
    pl("mid", "Delta", "2025-06-01T00:00:00Z"),
    pl("zero", "Apple", "0000-00-00 00:00:00"),
  ];
  const updated = (direction: string) =>
    ids(sortDeezerPlaylists(list, { order: "DATE_UPDATED", direction }, {}));

  it("puts the last modified first, undated ones last by name", () => {
    expect(updated("DESC")).toEqual([
      "new",
      "mid",
      "old",
      "zero",
      "bad",
      "none-z",
    ]);
  });

  it("keeps undated playlists last, by name, when the order is reversed", () => {
    expect(updated("ASC")).toEqual([
      "old",
      "mid",
      "new",
      "zero",
      "bad",
      "none-z",
    ]);
  });

  it("sorts by last played both ways, never-played last by name", () => {
    const playedAt = { old: 300, mid: 100, new: 200 };
    const by = (direction: string) =>
      ids(
        sortDeezerPlaylists(
          list,
          { order: "LAST_PLAYED", direction },
          playedAt,
        ),
      );
    expect(by("DESC")).toEqual(["old", "new", "mid", "zero", "bad", "none-z"]);
    expect(by("ASC")).toEqual(["mid", "new", "old", "zero", "bad", "none-z"]);
  });

  it("ignores malformed play dates", () => {
    const playedAt = {
      old: "yesterday",
      mid: Number.NaN,
      new: 5,
      bad: null,
    } as unknown as Record<string, number>;
    expect(
      ids(
        sortDeezerPlaylists(
          list,
          { order: "LAST_PLAYED", direction: "DESC" },
          playedAt,
        ),
      ),
    ).toEqual(["new", "zero", "old", "mid", "bad", "none-z"]);
  });

  it("sorts names with accents and Cyrillic, both ways", () => {
    const names = ["Яблоко", "zulu", "Été", "Арбуз", "eta", "Echo", "Борщ"];
    const named = names.map((n) => pl(n, n));
    const by = (direction: string) =>
      ids(sortDeezerPlaylists(named, { order: "NAME", direction }, {}));
    const asc = ["Echo", "eta", "Été", "zulu", "Арбуз", "Борщ", "Яблоко"];
    expect(by("ASC")).toEqual(asc);
    expect(by("DESC")).toEqual([...asc].reverse());
  });

  it("is stable and leaves its input alone", () => {
    const same = [pl("1", "Same"), pl("2", "Same"), pl("3", "Same")];
    for (const order of ["NAME", "DATE_UPDATED", "LAST_PLAYED"])
      for (const direction of ["ASC", "DESC"])
        expect(
          ids(sortDeezerPlaylists(same, { order, direction }, {})),
        ).toEqual(["1", "2", "3"]);
    const before = ids(list);
    updated("DESC");
    expect(ids(list)).toEqual(before);
  });

  it("falls back to last modified for an unknown saved order", () => {
    expect(
      ids(
        sortDeezerPlaylists(list, { order: "WHAT", direction: "DESC" }, {}),
      )[0],
    ).toBe("new");
  });
});

describe("parseDeezerDate", () => {
  it("reads both shapes Deezer sends as the same moment", () => {
    expect(parseDeezerDate("2024-01-02 03:04:05")).toBe(
      Date.UTC(2024, 0, 2, 3, 4, 5),
    );
    expect(parseDeezerDate("2024-01-02T03:04:05Z")).toBe(
      Date.UTC(2024, 0, 2, 3, 4, 5),
    );
    expect(parseDeezerDate("2024-01-02")).toBe(Date.UTC(2024, 0, 2));
  });

  it("rejects what is not a date", () => {
    for (const bad of [
      undefined,
      "",
      "soon",
      "0000-00-00 00:00:00",
      "2024-13-01",
      "2024-02-31 00:00:00",
      "2024-01-02 03:04:05 junk",
    ])
      expect(parseDeezerDate(bad)).toBeNull();
  });
});

describe("recordDeezerPlaylistPlay", () => {
  const source = (type: string, id: string): PlaybackSource => ({
    type,
    id,
    name: "Road trip",
    tracks: [],
  });
  const deezerTrack = { id: 1, title: "T", provider: "deezer" } as Track;

  beforeEach(() => localStorage.clear());

  it("dates the Deezer playlist being played", () => {
    const store = createStore();
    store.set(playbackSourceAtom, source("deezer-playlist", "7"));
    recordDeezerPlaylistPlay(store, deezerTrack, 1234);
    expect(store.get(deezerPlaylistPlayedAtAtom)).toEqual({ "7": 1234 });
  });

  it("credits the playlist, not a track queued by hand from another one", () => {
    const store = createStore();
    store.set(contextSourceAtom, source("deezer-playlist", "7"));
    store.set(playbackSourceAtom, source("deezer-playlist", "8"));
    recordDeezerPlaylistPlay(store, deezerTrack, 1);
    expect(store.get(deezerPlaylistPlayedAtAtom)).toEqual({ "7": 1 });
  });

  it("ignores other sources and other services", () => {
    const store = createStore();
    recordDeezerPlaylistPlay(store, deezerTrack, 1);
    store.set(playbackSourceAtom, source("playlist", "7"));
    recordDeezerPlaylistPlay(store, deezerTrack, 1);
    store.set(playbackSourceAtom, source("deezer-album", "7"));
    recordDeezerPlaylistPlay(store, deezerTrack, 1);
    store.set(playbackSourceAtom, source("deezer-playlist", "7"));
    recordDeezerPlaylistPlay(store, { ...deezerTrack, provider: "tidal" }, 1);
    expect(store.get(deezerPlaylistPlayedAtAtom)).toEqual({});
  });

  it("adds to the dates saved by an earlier run", async () => {
    localStorage.setItem(
      "sone.deezer-playlist-played-at.v1",
      JSON.stringify({ "3": 10 }),
    );
    // A new run: the module reads the disk again.
    vi.resetModules();
    const lib = await import("./deezerPlaylistSort");
    const playback = await import("../atoms/playback");
    const store = createStore();
    store.set(playback.playbackSourceAtom, source("deezer-playlist", "7"));
    lib.recordDeezerPlaylistPlay(store, deezerTrack, 20);
    expect(
      JSON.parse(localStorage.getItem("sone.deezer-playlist-played-at.v1")!),
    ).toEqual({ "3": 10, "7": 20 });
  });
});
