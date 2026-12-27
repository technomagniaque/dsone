import { atom, type createStore } from "jotai";
import {
  QUEUED_SERVICES,
  currentTrackAtom,
  isPlayingAtom,
  playerServiceAtom,
  queueEpochAtom,
  serviceQueues,
  shuffleAtom,
  streamInfoAtom,
  type QueuedService,
} from "../atoms/playback";
import { parkedTrackAtom } from "../atoms/spotify";
import type { Provider } from "../types";
import { isSpotify, matchProvider } from "./provider";
import { ownCurrentTrack } from "./spotifySession";

type Store = ReturnType<typeof createStore>;

/** The queue a track belongs in; null for Spotify, whose queue is Soloist's. */
export const queueServiceOf = (track: {
  provider?: Provider;
}): QueuedService | null =>
  matchProvider<QueuedService | null>(track, {
    tidal: () => "tidal",
    deezer: () => "deezer",
    spotify: () => null,
  });

/** Queues that wait for their turn, with the track each was left on. */
export const waitingQueuesAtom = atom((get) => {
  const player = get(playerServiceAtom);
  const spotifyPlays = isSpotify(get(currentTrackAtom));
  return QUEUED_SERVICES.filter((s) => s !== player || spotifyPlays)
    .map((service) => {
      const q = serviceQueues[service];
      return {
        service,
        current: get(service === player ? parkedTrackAtom : q.current),
        count: get(q.manualQueue).length + get(q.queue).length,
      };
    })
    .filter((w) => w.current !== null || w.count > 0);
});

export const isWaiting = (store: Store, service: QueuedService): boolean =>
  store.get(waitingQueuesAtom).some((w) => w.service === service);

/** True when the player holds nothing a change of queue would put aside. */
export const isPlayerFree = (store: Store): boolean => {
  const q = serviceQueues[store.get(playerServiceAtom)];
  return (
    store.get(currentTrackAtom) === null &&
    store.get(q.queue).length === 0 &&
    store.get(q.manualQueue).length === 0
  );
};

/** Shuffle mode of a service, whether its queue is on the player or waits. */
export const shuffleOf = (store: Store, service: QueuedService): boolean => {
  const own =
    store.get(playerServiceAtom) === service
      ? null
      : store.get(serviceQueues[service].shuffle);
  return own ?? store.get(shuffleAtom);
};

/** Puts the queue of `service` on the player. The one that was there waits
 *  untouched, with its current track. Returns true when the audio pipeline
 *  still holds that track: the caller has to stop it. */
export function bringQueue(store: Store, service: QueuedService): boolean {
  const from = store.get(playerServiceAtom);
  if (from === service) return false;
  const leaving = serviceQueues[from];
  const arriving = serviceQueues[service];
  const left = ownCurrentTrack(store);
  const next = store.get(arriving.current);
  const shuffle = shuffleOf(store, service);

  store.set(leaving.current, left);
  store.set(leaving.shuffle, store.get(shuffleAtom));
  store.set(playerServiceAtom, service);
  store.set(shuffleAtom, shuffle);
  store.set(arriving.current, null);
  store.set(arriving.shuffle, null);

  if (isSpotify(store.get(currentTrackAtom))) {
    store.set(parkedTrackAtom, next);
    return false;
  }
  store.set(isPlayingAtom, false);
  store.set(streamInfoAtom, null);
  store.set(currentTrackAtom, next);
  return left !== null;
}

/** Forgets the queue, the history and the waiting track of one service. A list
 *  still loading page by page stops filling it. */
export function emptyQueue(store: Store, service: QueuedService): void {
  const q = serviceQueues[service];
  store.set(queueEpochAtom, service);
  store.set(q.queue, []);
  store.set(q.manualQueue, []);
  store.set(q.originalQueue, null);
  store.set(q.history, []);
  store.set(q.playbackSource, null);
  store.set(q.contextSource, null);
  store.set(q.current, null);
  store.set(q.shuffle, null);
}
