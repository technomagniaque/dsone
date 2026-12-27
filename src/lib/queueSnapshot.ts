import type { createStore } from "jotai";
import {
  QUEUED_SERVICES,
  currentTrackAtom,
  playerServiceAtom,
  serviceQueues,
  type QueuedService,
} from "../atoms/playback";
import type {
  PlaybackSnapshot,
  PlaybackSource,
  QueuedTrack,
  SavedQueue,
  Track,
} from "../types";
import {
  filterSnapshotTracks,
  isContentBlocked,
  readContentPrefs,
} from "./contentFilter";
import { hasKnownProvider, providerOf } from "./provider";
import { advanceCounterPast, ensureQid } from "./qid";
import { ownCurrentTrack } from "./spotifySession";

type Store = ReturnType<typeof createStore>;
type Prefs = ReturnType<typeof readContentPrefs>;
type Queue = Required<Omit<SavedQueue, "playbackSource" | "contextSource">> & {
  playbackSource: PlaybackSource | null;
  contextSource: PlaybackSource | null;
  shuffle: boolean | null;
};

const MAX_HISTORY_TRACKS = 500;

/** Drops what cannot be played back, including tracks of a service only a newer
 *  version knows: they must never be taken for TIDAL ones. */
const isValidTrack = (t: unknown): t is Track =>
  !!t && typeof (t as Track).id === "number" && hasKnownProvider(t as Track);

/** The source a track was played from is only of use while dsone runs. */
function withoutRuntimeFields(track: Track): Track {
  const copy = { ...track } as Track & {
    _playingFrom?: unknown;
    _contextFrom?: unknown;
  };
  delete copy._playingFrom;
  delete copy._contextFrom;
  return copy;
}

const saveTracks = (tracks: Track[]) => tracks.map(withoutRuntimeFields);
const saveSource = (source: PlaybackSource | null) =>
  source && { ...source, tracks: saveTracks(source.tracks) };

function saveQueue(
  store: Store,
  service: QueuedService,
  current: Track | null,
): SavedQueue {
  const q = serviceQueues[service];
  const original = store.get(q.originalQueue);
  return {
    currentTrack: current && withoutRuntimeFields(current),
    queue: saveTracks(store.get(q.queue)),
    history: saveTracks(store.get(q.history).slice(-MAX_HISTORY_TRACKS)),
    manualQueue: saveTracks(store.get(q.manualQueue)),
    originalQueue: original && saveTracks(original),
    playbackSource: saveSource(store.get(q.playbackSource)),
    contextSource: saveSource(store.get(q.contextSource)),
  };
}

/** Every queue dsone keeps. Never Spotify's. */
export function snapshotQueues(store: Store): PlaybackSnapshot {
  const player = store.get(playerServiceAtom);
  const waiting: PlaybackSnapshot["waiting"] = {};
  for (const service of QUEUED_SERVICES) {
    if (service === player) continue;
    const q = serviceQueues[service];
    waiting[service] = {
      ...saveQueue(store, service, store.get(q.current)),
      shuffle: store.get(q.shuffle),
    };
  }
  return {
    ...saveQueue(store, player, ownCurrentTrack(store)),
    service: player,
    waiting,
  };
}

function readTracks(tracks: unknown, prefs: Prefs): QueuedTrack[] {
  if (!Array.isArray(tracks)) return [];
  const valid = tracks
    .filter(isValidTrack)
    .map((t) => ensureQid(withoutRuntimeFields(t) as QueuedTrack));
  return filterSnapshotTracks(valid, prefs);
}

const readSource = (
  source: SavedQueue["playbackSource"],
  prefs: Prefs,
): PlaybackSource | null =>
  source ? { ...source, tracks: readTracks(source.tracks, prefs) } : null;

function readQueue(
  saved: Partial<SavedQueue> & { shuffle?: boolean | null },
  prefs: Prefs,
): Queue {
  const current = isValidTrack(saved.currentTrack)
    ? withoutRuntimeFields(saved.currentTrack)
    : null;
  return {
    currentTrack: current && !isContentBlocked(current, prefs) ? current : null,
    queue: readTracks(saved.queue, prefs),
    history: readTracks(saved.history, prefs).slice(-MAX_HISTORY_TRACKS),
    manualQueue: readTracks(saved.manualQueue, prefs),
    originalQueue: Array.isArray(saved.originalQueue)
      ? readTracks(saved.originalQueue, prefs)
      : null,
    playbackSource: readSource(saved.playbackSource, prefs),
    contextSource: readSource(saved.contextSource, prefs),
    shuffle: saved.shuffle ?? null,
  };
}

/** The part of a mixed queue that belongs to one service, in the same order. */
function partOf(mixed: Queue, service: QueuedService, player: boolean): Queue {
  const mine = (t: Track) => providerOf(t) === service;
  const source = (s: PlaybackSource | null) => {
    if (!s || s.tracks.length === 0) return player ? s : null;
    const tracks = s.tracks.filter(mine);
    return tracks.length > 0 ? { ...s, tracks } : null;
  };
  const original = mixed.originalQueue?.filter(mine) ?? null;
  return {
    currentTrack: player ? mixed.currentTrack : null,
    queue: mixed.queue.filter(mine),
    history: mixed.history.filter(mine),
    manualQueue: mixed.manualQueue.filter(mine),
    originalQueue: player || original?.length ? original : null,
    playbackSource: source(mixed.playbackSource),
    contextSource: source(mixed.contextSource),
    shuffle: original?.length ? true : null,
  };
}

const isQueued = (service: unknown): service is QueuedService =>
  QUEUED_SERVICES.includes(service as QueuedService);

/** Puts the saved queues back. A snapshot of a version with a single queue is
 *  shared out between the services its tracks come from. */
export function restoreQueues(store: Store, raw: string): void {
  const parsed = JSON.parse(raw) as Partial<PlaybackSnapshot>;
  const prefs = readContentPrefs(store);
  const flat = readQueue(parsed, prefs);

  const queues = {} as Record<QueuedService, Queue>;
  let player: QueuedService;
  if (isQueued(parsed.service)) {
    player = parsed.service;
    for (const service of QUEUED_SERVICES)
      queues[service] =
        service === player
          ? flat
          : readQueue(parsed.waiting?.[service] ?? {}, prefs);
  } else {
    const first =
      flat.currentTrack ??
      flat.manualQueue[0] ??
      flat.queue[0] ??
      flat.history[flat.history.length - 1] ??
      null;
    const owner = providerOf(first);
    player = isQueued(owner) ? owner : "tidal";
    for (const service of QUEUED_SERVICES)
      queues[service] = partOf(flat, service, service === player);
  }

  // New ids must not collide with the restored ones.
  advanceCounterPast(
    Object.values(queues)
      .flatMap((q) => [
        ...q.queue,
        ...q.history,
        ...q.manualQueue,
        ...(q.originalQueue ?? []),
        ...(q.playbackSource?.tracks ?? []),
        ...(q.contextSource?.tracks ?? []),
        ...(q.currentTrack ? [q.currentTrack] : []),
      ])
      .map((t) => ensureQid(t as QueuedTrack)),
  );

  store.set(playerServiceAtom, player);
  for (const service of QUEUED_SERVICES) {
    const saved = queues[service];
    const q = serviceQueues[service];
    store.set(q.queue, saved.queue);
    store.set(q.history, saved.history);
    store.set(q.manualQueue, saved.manualQueue);
    store.set(q.originalQueue, saved.originalQueue);
    store.set(q.playbackSource, saved.playbackSource);
    store.set(q.contextSource, saved.contextSource);
    if (service === player) {
      if (saved.currentTrack) store.set(currentTrackAtom, saved.currentTrack);
    } else {
      store.set(q.current, saved.currentTrack);
      store.set(q.shuffle, saved.shuffle);
    }
  }
}

/** Calls back whenever something a snapshot holds has changed. */
export function watchQueues(store: Store, changed: () => void): () => void {
  const parts = QUEUED_SERVICES.flatMap((service) => {
    const q = serviceQueues[service];
    return [
      q.queue,
      q.history,
      q.manualQueue,
      q.originalQueue,
      q.playbackSource,
      q.contextSource,
      q.current,
      q.shuffle,
    ];
  });
  const stops = [currentTrackAtom, playerServiceAtom, ...parts].map((a) =>
    store.sub(a, changed),
  );
  return () => stops.forEach((stop) => stop());
}
