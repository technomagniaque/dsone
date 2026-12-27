import { act, render } from "@testing-library/react";
import { createStore, Provider } from "jotai";
import { describe, expect, it, vi } from "vitest";
import {
  currentTrackAtom,
  signalPathAtom,
  streamInfoAtom,
  type SignalPath,
} from "../../atoms/playback";
import { EMPTY_SPOTIFY_STATE, spotifyStateAtom } from "../../atoms/spotify";
import type { SpotifyItem } from "../../api/spotify";
import { SPOTIFY_TIERS } from "../../lib/spotifyQuality";
import { applySpotifyState } from "../../lib/spotifySession";
import QualityBadge from "../QualityBadge";
import SignalPathPanel from "../SignalPathPanel";
import SpotifyQualityTable from "./SpotifyQualityTable";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => null) }));
vi.mock("../../hooks/useSignalPathRefresh", () => ({
  useSignalPathRefresh: () => {},
}));
vi.mock("../../hooks/useAudioOutputProfiles", () => ({
  useAudioOutputProfiles: () => ({ profiles: [], select: vi.fn() }),
}));

const item: SpotifyItem = {
  uri: "spotify:track:x",
  kind: "track",
  name: "Song",
  artists: [],
  album: null,
  cover: null,
  durationMs: 1000,
  explicit: false,
};

function show(ui: React.ReactElement) {
  const store = createStore();
  const report = (tier: string, bitDepth: number | null = null) =>
    act(() =>
      applySpotifyState(store, {
        ...EMPTY_SPOTIFY_STATE,
        active: true,
        deviceName: "dsone (test)",
        playback: {
          ...EMPTY_SPOTIFY_STATE.playback,
          status: "playing",
          item,
          quality: { tier, bitDepth },
        },
      }),
    );
  report("high");
  const { container } = render(<Provider store={store}>{ui}</Provider>);
  const current = () =>
    [...container.querySelectorAll("[aria-current]")].map((e) => e.textContent);
  return { store, report, container, current };
}

describe("SpotifyQualityTable", () => {
  it("always lists the five levels and marks the one playing", () => {
    const { report, container, current } = show(<SpotifyQualityTable />);
    for (const { tier, name, detail } of SPOTIFY_TIERS) {
      report(tier);
      expect(container.querySelectorAll("li")).toHaveLength(5);
      expect(current()).toHaveLength(1);
      expect(current()[0]).toContain(name);
      if (tier !== "lossless") expect(current()[0]).toContain(detail);
    }
    expect(container.textContent).toContain("bit depth pending");
    expect(container.textContent).not.toContain("choose Lossless");
    report("lossless", 24);
    expect(current()[0]).toContain("24-BIT/44.1 kHz · FLAC");
    report("low");
    expect(container.textContent).toContain("dsone (test), and choose");
  });

  it("marks nothing when Soloist does not say", () => {
    const { report, container, current } = show(<SpotifyQualityTable />);
    report("unknown");
    expect(current()).toEqual([]);
    expect(container.textContent).toContain("Quality not reported");
  });

  it("marks nothing when nothing plays", () => {
    const { store, current } = show(<SpotifyQualityTable />);
    act(() => store.set(spotifyStateAtom, EMPTY_SPOTIFY_STATE));
    expect(current()).toEqual([]);
  });
});

/** What shows in a window wide enough: jsdom applies no style. */
const wide = (container: HTMLElement) => {
  const copy = container.cloneNode(true) as HTMLElement;
  copy.querySelector(".max-\\[900px\\]\\:inline")?.remove();
  return copy.textContent;
};

describe("the player bar's badge", () => {
  it("shows level and bitrate without a click, and follows changes", () => {
    const { report, container } = show(<QualityBadge onClick={() => {}} />);
    expect(container.textContent).toBe("~160 kbit/sHIGH");
    report("lossless");
    expect(wide(container)).toBe("bit depth pendingLOSSLESS");
    report("lossless", 16);
    expect(wide(container)).toBe("16-BIT/44.1 kHz · FLACLOSSLESS");
    report("lossless", 24);
    expect(wide(container)).toBe("24-BIT/44.1 kHz · FLACLOSSLESS");
    report("unknown");
    expect(container.textContent).toBe("QUALITY NOT REPORTED");
  });

  it("keeps level and bit depth when the window is narrow", () => {
    const { report, container } = show(<QualityBadge onClick={() => {}} />);
    const { className } = container.querySelector("button")!;
    expect(className).toContain("shrink-0");
    expect(className).toContain("whitespace-nowrap");
    report("lossless", 16);
    container.querySelector(".max-\\[900px\\]\\:hidden")!.remove();
    expect(container.textContent).toBe("16-BITLOSSLESS");
  });

  it("is unchanged for the other services", () => {
    const { store, container } = show(<QualityBadge />);
    act(() => {
      store.set(currentTrackAtom, null);
      store.set(streamInfoAtom, {
        url: "",
        bitDepth: 24,
        sampleRate: 96000,
        codec: "FLAC",
        audioQuality: "HI_RES_LOSSLESS",
      });
    });
    expect(container.textContent).toBe("24-BIT 96kHz FLACHI-RES LOSSLESS");
  });
});

describe("the signal path window", () => {
  it("is never pristine for a compressed source, and lists the levels", () => {
    const { store, report, container } = show(
      <SignalPathPanel open onClose={() => {}} />,
    );
    act(() =>
      store.set(signalPathAtom, {
        backend: "DirectAlsa",
        exclusiveMode: true,
        bitPerfect: true,
        decodedFormat: "S24LE",
        decodedRate: 44100,
        outputFormat: "S24LE",
        outputRate: 44100,
        userVolume: 1,
        normGainFactor: 1,
        volumeNormalization: false,
        resampledFrom: null,
        formatFallbackFrom: null,
      } as SignalPath),
    );
    expect(container.textContent).toContain("MODIFIED");
    expect(container.textContent).toContain("Lossy source");
    expect(container.textContent).toContain("HIGH · ~160 kbit/s");
    expect(container.textContent).toContain("Spotify quality");
    report("lossless", 16);
    expect(container.textContent).toContain(
      "LOSSLESS · 16-BIT/44.1 kHz · FLAC reaches your DAC untouched",
    );
  });
});
