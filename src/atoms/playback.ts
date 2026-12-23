import { atom, type PrimitiveAtom, type SetStateAction } from "jotai";
import { atomWithStorage } from "jotai/utils";
import type { Track, StreamInfo, PlaybackSource, Provider } from "../types";

export interface DacHwParams {
  cardIndex: number;
  cardName: string;
  pcmDevice: string;
  format: string;
  rate: number;
  channels: number;
  periodSize: number;
  bufferSize: number;
  state: "Active" | "Closed";
}

export interface VirtualHop {
  name: string;
  /** Rate this hop runs at; null when unknown. */
  rate: number | null;
}

export interface OsMixerInfo {
  server: string; // "PipeWire" | "PulseAudio" | "Unknown"
  defaultSinkName: string;
  /** Sink SONE's stream feeds. */
  sinkName: string;
  /** Empty when unknown. */
  sinkFormat: string;
  /** Rate the mixer runs at; null when it can't be determined. */
  sinkRate: number | null;
  sinkChannels: number;
  /** Linear amplitude multiplier the OS applies along the route. 1.0 = unity, 0.0 = mute. */
  sinkVolume: number;
  /** `sinkVolume` on the cubic slider scale the OS volume widget uses. */
  sinkVolumePercent: number;
  sinkMuted: boolean;
  /** Virtual sinks (effects, loopbacks) between `sinkName` and the device. */
  virtualRoute: VirtualHop[];
  /** Rate at the device; null when unknown. */
  deviceRate: number | null;
}

export interface SignalPath {
  backend: string | null;
  decodedFormat: string | null;
  decodedRate: number | null;
  decodedChannels: number | null;
  outputFormat: string | null;
  outputRate: number | null;
  outputChannels: number | null;
  outputDevice: string | null;
  exclusiveMode: boolean;
  bitPerfect: boolean;
  volumeNormalization: boolean;
  userVolume: number; // amplitude (was slider position)
  normGainFactor: number;
  resampledFrom: number | null;
  resampledTo: number | null;
  promotedFrom: string | null;
  promotedTo: string | null;
  formatFallbackFrom: string | null;
  formatFallbackTo: string | null;
  dac: DacHwParams | null;
  osMixer: OsMixerInfo | null;
  /** Set while exclusive / bit-perfect is suspended after a failure and
   *  playback runs on the default output. Holds the reason. */
  fallbackReason?: string | null;
}

export const signalPathAtom = atom<SignalPath | null>(null);

/** Services whose queue dsone keeps. Spotify's is kept by Soloist. */
export type QueuedService = Exclude<Provider, "spotify">;
export const QUEUED_SERVICES: QueuedService[] = ["tidal", "deezer"];

const newServiceQueue = () => ({
  queue: atom<Track[]>([]),
  history: atom<Track[]>([]),
  manualQueue: atom<Track[]>([]),
  originalQueue: atom<Track[] | null>(null),
  playbackSource: atom<PlaybackSource | null>(null),
  contextSource: atom<PlaybackSource | null>(null),
  trackGain: atom(true),
  /** Incremented whenever this service's context queue is replaced. */
  epoch: atom(0),
  /** Only while the queue waits: its current track and its shuffle mode. On the
   *  player they are in `currentTrackAtom` and `shuffleAtom`. */
  current: atom<Track | null>(null),
  shuffle: atom<boolean | null>(null),
});
export type ServiceQueue = ReturnType<typeof newServiceQueue>;

export const serviceQueues: Record<QueuedService, ServiceQueue> = {
  tidal: newServiceQueue(),
  deezer: newServiceQueue(),
};

/** The service whose queue is on the player. Changed by `bringQueue` only. */
export const playerServiceAtom = atom<QueuedService>("tidal");

/** One part of the queue on the player: the same atom for every service. */
const onPlayer = <T>(part: (queue: ServiceQueue) => PrimitiveAtom<T>) =>
  atom(
    (get) => get(part(serviceQueues[get(playerServiceAtom)])),
    (get, set, value: SetStateAction<T>) =>
      set(part(serviceQueues[get(playerServiceAtom)]), value),
  );

export const isPlayingAtom = atom(false);
export const currentTrackAtom = atom<Track | null>(null);
export const volumeAtom = atomWithStorage("sone.volume.v1", 1.0, undefined, {
  getOnInit: true,
});
export const queueAtom = onPlayer((q) => q.queue);
export const historyAtom = onPlayer((q) => q.history);
export const streamInfoAtom = atom<StreamInfo | null>(null);
export const preMuteVolumeAtom = atom<number>(0);
export const autoplayAtom = atomWithStorage("sone.autoplay.v1", false);

/** true = use track replay gain (shuffle/mixed queue), false = use album replay gain (album in order) */
export const useTrackGainAtom = onPlayer((q) => q.trackGain);

export const repeatAtom = atomWithStorage("sone.repeat.v1", 0); // 0 = off, 1 = repeat-all, 2 = repeat-one
export const shuffleAtom = atomWithStorage("sone.shuffle.v1", false);
export const manualQueueAtom = onPlayer((q) => q.manualQueue);
export const originalQueueAtom = onPlayer((q) => q.originalQueue);
export const playbackSourceAtom = onPlayer((q) => q.playbackSource);
export const contextSourceAtom = onPlayer((q) => q.contextSource);
/** Changes whenever the context queue of any service is replaced wholesale.
 *  Setting it counts one more replacement, for the service on the player unless
 *  another is named. */
export const queueEpochAtom = atom(
  (get) => QUEUED_SERVICES.reduce((n, s) => n + get(serviceQueues[s].epoch), 0),
  (get, set, service?: QueuedService) =>
    set(serviceQueues[service ?? get(playerServiceAtom)].epoch, (n) => n + 1),
);

export const allowExplicitAtom = atomWithStorage(
  "sone.allowExplicit.v1",
  true,
  undefined,
  { getOnInit: true },
);
export const allowAiAtom = atomWithStorage("sone.allowAi.v1", true, undefined, {
  getOnInit: true,
});

export const exclusiveModeAtom = atom(false);
export const bitPerfectAtom = atom(false);

/** Gapless playback kill-switch (Normal mode only). Default ON. */
export const gaplessAtom = atom(true);
/** Max streaming-quality ceiling: "HI_RES_LOSSLESS" | "LOSSLESS" | "HIGH". Backend-authoritative. */
export const maxQualityAtom = atom("HI_RES_LOSSLESS");
export const exclusiveDeviceAtom = atom<string | null>(null);
export const volumeNormalizationAtom = atom(false);

interface BitPerfectPreviousState {
  volume: number;
  volumeNormalization: boolean;
}

export const bitPerfectPreviousStateAtom =
  atomWithStorage<BitPerfectPreviousState | null>(
    "sone.bitPerfect.previousState.v1",
    null,
    undefined,
    { getOnInit: true },
  );

/** Consecutive auto-advance failures for unplayable tracks.
 *  Only mutated by playNext's skip-loop; reset on successful play. */
export const consecutiveFailCountAtom = atom(0);

/** Global explicit user-pause intent. Written by every pauseTrack/resumeTrack/
 *  playTrack/playNext path (instance-independent, unlike a per-hook ref) so that
 *  gapless advanceToTrack can never resume audio the user paused. */
export const userPausedAtom = atom(false);
