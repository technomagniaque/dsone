import { act, cleanup, renderHook } from "@testing-library/react";
import { Provider, createStore } from "jotai";
import type { PropsWithChildren } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(() => Promise.resolve({})),
}));

import { invoke } from "@tauri-apps/api/core";
import {
  currentTrackAtom,
  historyAtom,
  isPlayingAtom,
  manualQueueAtom,
  playbackSourceAtom,
  playerServiceAtom,
  queueAtom,
  serviceQueues,
  shuffleAtom,
} from "../atoms/playback";
import { parkedTrackAtom } from "../atoms/spotify";
import { ToastProvider } from "../contexts/ToastContext";
import { restoreQueues, snapshotQueues } from "../lib/queueSnapshot";
import { waitingQueuesAtom } from "../lib/serviceQueue";
import type { TrackPage } from "../lib/trackSources";
import type { Provider as Service, Track } from "../types";
import { usePlaySource } from "./usePlaySource";
import { usePlaybackActions } from "./usePlaybackActions";

const mk = (id: number, provider?: Service) =>
  ({ id, title: `T${id}`, duration: 100, provider }) as unknown as Track;
const list = (from: number, to: number, provider?: Service) =>
  Array.from({ length: to - from + 1 }, (_, i) => mk(from + i, provider));
const ids = (tracks: Track[]) => tracks.map((t) => t.id);
const meta = (id: string) => ({ type: "playlist", id, name: id });
const commands = () => vi.mocked(invoke).mock.calls.map(([c]) => c);

function setup() {
  const store = createStore();
  const wrapper = ({ children }: PropsWithChildren) => (
    <Provider store={store}>
      <ToastProvider>{children}</ToastProvider>
    </Provider>
  );
  const { result } = renderHook(
    () => ({ play: usePlaySource(), ...usePlaybackActions() }),
    { wrapper },
  );
  return { store, result };
}

beforeEach(() => {
  localStorage.clear();
  vi.mocked(invoke).mockClear();
});
afterEach(cleanup);

describe("one queue per service", () => {
  it("puts the queue aside when another service plays, and goes on with it", async () => {
    const { store, result } = setup();
    await act(() =>
      result.current.play({ meta: meta("tidal"), loaded: list(1, 4) }),
    );
    await act(() => result.current.playNext({ explicit: true }));
    act(() => result.current.addToQueue(mk(9)));
    const queue = store.get(queueAtom);
    const history = store.get(historyAtom);
    const source = store.get(playbackSourceAtom);
    vi.mocked(invoke).mockClear();

    await act(() =>
      result.current.play({
        meta: meta("deezer"),
        loaded: list(1, 3, "deezer"),
      }),
    );
    expect(store.get(currentTrackAtom)?.provider).toBe("deezer");
    expect(ids(store.get(queueAtom))).toEqual([2, 3]);
    expect(store.get(historyAtom)).toEqual([]);
    expect(store.get(manualQueueAtom)).toEqual([]);
    expect(commands().indexOf("stop_track")).toBeLessThan(
      commands().indexOf("play_deezer_track"),
    );
    expect(store.get(waitingQueuesAtom)).toMatchObject([
      { service: "tidal", current: { id: 2 }, count: 3 },
    ]);

    await act(() => result.current.resumeQueue("tidal"));
    expect(store.get(currentTrackAtom)).toMatchObject({ id: 2 });
    expect(store.get(isPlayingAtom)).toBe(true);
    expect(store.get(queueAtom)).toEqual(queue);
    expect(store.get(historyAtom)).toEqual(history);
    expect(store.get(playbackSourceAtom)).toEqual(source);
    expect(ids(store.get(manualQueueAtom))).toEqual([9]);
    expect(store.get(serviceQueues.deezer.current)?.id).toBe(1);
  });

  it("keeps the shuffle mode of each service", async () => {
    const { store, result } = setup();
    await act(() =>
      result.current.play({ meta: meta("t"), loaded: list(1, 4) }),
    );
    act(() => result.current.toggleShuffle());
    await act(() =>
      result.current.play({ meta: meta("d"), loaded: list(1, 4, "deezer") }),
    );
    act(() => result.current.toggleShuffle());
    expect(store.get(shuffleAtom)).toBe(false);
    await act(() => result.current.resumeQueue("tidal"));
    expect(store.get(shuffleAtom)).toBe(true);
    act(() => result.current.toggleShuffle());
    expect(ids(store.get(queueAtom))).toEqual([2, 3, 4]);
  });

  it("adds a track to the queue of its own service", async () => {
    const { store, result } = setup();
    // Nothing on the player: the first track decides whose queue it shows.
    act(() => result.current.addToQueue(mk(1, "deezer")));
    expect(store.get(playerServiceAtom)).toBe("deezer");
    act(() => result.current.playNextInQueue(mk(5)));
    expect(store.get(playerServiceAtom)).toBe("deezer");
    expect(ids(store.get(manualQueueAtom))).toEqual([1]);
    expect(ids(store.get(serviceQueues.tidal.manualQueue))).toEqual([5]);
    await act(() => result.current.resumeQueue("tidal"));
    expect(store.get(currentTrackAtom)).toMatchObject({ id: 5 });
  });

  it("goes on filling a long list while another service plays", async () => {
    const { store, result } = setup();
    let resolve!: (p: TrackPage) => void;
    const page = new Promise<TrackPage>((r) => (resolve = r));
    await act(() =>
      result.current.play({
        meta: meta("t"),
        loaded: list(1, 50),
        fetchPage: () => page,
      }),
    );
    await act(() =>
      result.current.play({ meta: meta("d"), loaded: list(1, 2, "deezer") }),
    );
    await act(async () => {
      resolve({ items: list(51, 60), hasMore: false });
      await page;
    });
    expect(store.get(serviceQueues.tidal.queue)).toHaveLength(59);
    expect(ids(store.get(queueAtom))).toEqual([2]);
  });

  it("changes queue behind Spotify without mixing the parked tracks", async () => {
    const { store, result } = setup();
    await act(() =>
      result.current.play({ meta: meta("t"), loaded: list(1, 3) }),
    );
    const parked = store.get(currentTrackAtom);
    act(() => {
      store.set(parkedTrackAtom, parked);
      store.set(currentTrackAtom, mk(7, "spotify"));
    });
    await act(() => result.current.playSingle(mk(1, "deezer")));
    expect(store.get(currentTrackAtom)?.provider).toBe("deezer");
    expect(store.get(historyAtom)).toEqual([]);
    expect(store.get(parkedTrackAtom)).toBeNull();
    expect(store.get(serviceQueues.tidal.current)).toBe(parked);
  });
});

describe("saved queues", () => {
  const reload = (snapshot: unknown) => {
    const store = createStore();
    restoreQueues(store, JSON.stringify(snapshot));
    return store;
  };
  const own = (store: ReturnType<typeof createStore>, s: "tidal" | "deezer") =>
    [
      serviceQueues[s].queue,
      serviceQueues[s].history,
      serviceQueues[s].manualQueue,
      serviceQueues[s].originalQueue,
    ].map((a) => (store.get(a) ?? []).map((t) => t.id));

  it("comes back the same, for every service", async () => {
    const { store, result } = setup();
    await act(() =>
      result.current.play({ meta: meta("t"), loaded: list(1, 4) }),
    );
    act(() => result.current.toggleShuffle());
    await act(() =>
      result.current.play({ meta: meta("d"), loaded: list(5, 8, "deezer") }),
    );
    const saved = snapshotQueues(store);
    expect(snapshotQueues(reload(saved))).toEqual(
      JSON.parse(JSON.stringify(saved)),
    );
  });

  it("shares out a mixed queue of an older version, losing nothing", () => {
    const d = (id: number) => mk(id, "deezer");
    const store = reload({
      currentTrack: d(1),
      queue: [mk(1), d(2), mk(3), d(4)],
      history: [d(5), mk(6)],
      manualQueue: [mk(7), d(8)],
      originalQueue: [d(4), mk(3), d(2), mk(1)],
      playbackSource: { ...meta("d"), tracks: [d(1), d(2), d(4)] },
      contextSource: null,
    });
    expect(store.get(playerServiceAtom)).toBe("deezer");
    expect(store.get(currentTrackAtom)?.id).toBe(1);
    expect(own(store, "deezer")).toEqual([[2, 4], [5], [8], [4, 2]]);
    expect(own(store, "tidal")).toEqual([[1, 3], [6], [7], [3, 1]]);
    expect(store.get(playbackSourceAtom)?.id).toBe("d");
    expect(store.get(serviceQueues.tidal.playbackSource)).toBeNull();
  });

  it("stays readable by a version with a single queue", async () => {
    const { store, result } = setup();
    await act(() =>
      result.current.play({ meta: meta("t"), loaded: list(1, 3) }),
    );
    const saved = snapshotQueues(store);
    expect(saved.currentTrack?.id).toBe(1);
    expect(ids(saved.queue)).toEqual([2, 3]);
  });

  it("ignores damaged parts", () => {
    const store = reload({
      service: "deezer",
      queue: 3,
      waiting: { tidal: 1 },
    });
    expect(store.get(queueAtom)).toEqual([]);
    expect(store.get(waitingQueuesAtom)).toEqual([]);
  });
});
