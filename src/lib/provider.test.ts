import { describe, it, expect, vi } from "vitest";
import type { Provider } from "../types";
import {
  hasKnownProvider,
  isDeezer,
  isSameTrack,
  matchProvider,
  nextTrackCommandFor,
  PROVIDER_LABELS,
  PROVIDERS,
  providerOf,
  playCommandFor,
  resolveSearchProvider,
} from "./provider";

describe("provider dispatch", () => {
  it("plays Deezer tracks through the Deezer commands", () => {
    const t = { id: 3135556, provider: "deezer" as const };
    expect(isDeezer(t)).toBe(true);
    expect(playCommandFor(t)).toBe("play_deezer_track");
    expect(nextTrackCommandFor(t)).toBe("set_next_deezer_track");
  });

  it("keeps TIDAL (and untagged legacy) tracks on the TIDAL commands", () => {
    for (const t of [{ id: 1 }, { id: 1, provider: "tidal" as const }]) {
      expect(isDeezer(t)).toBe(false);
      expect(playCommandFor(t)).toBe("play_tidal_track");
      expect(nextTrackCommandFor(t)).toBe("set_next_track");
    }
    expect(isDeezer(null)).toBe(false);
  });

  it("never treats a TIDAL and a Deezer track with the same id as one", () => {
    expect(isSameTrack({ id: 7 }, { id: 7, provider: "deezer" })).toBe(false);
    expect(isSameTrack({ id: 7 }, { id: 7, provider: "tidal" })).toBe(true);
    expect(
      isSameTrack({ id: 7, provider: "deezer" }, { id: 7, provider: "deezer" }),
    ).toBe(true);
    expect(isSameTrack(null, { id: 7 })).toBe(false);
  });
});

// A service this build does not know, as a newer dsone could have saved one.
const unknown = { id: 7, provider: "qobuz" as unknown as Provider };

describe("providerOf", () => {
  it("reads the tag, and takes untagged legacy items for TIDAL", () => {
    expect(providerOf({ provider: "deezer" })).toBe("deezer");
    expect(providerOf({ provider: "tidal" })).toBe("tidal");
    expect(providerOf({})).toBe("tidal");
    expect(providerOf(null)).toBe("tidal");
    expect(providerOf(undefined)).toBe("tidal");
  });

  it("lists every service once, with a label", () => {
    expect(PROVIDERS).toEqual(["tidal", "deezer", "spotify"]);
    expect(PROVIDERS.map((p) => PROVIDER_LABELS[p])).toEqual([
      "TIDAL",
      "Deezer",
      "Spotify",
    ]);
  });
});

describe("matchProvider", () => {
  it("runs only the branch of the item's service", () => {
    const tidal = vi.fn(() => "t");
    const deezer = vi.fn(() => "d");
    const spotify = vi.fn(() => "s");
    expect(
      matchProvider({ provider: "deezer" }, { tidal, deezer, spotify }),
    ).toBe("d");
    expect(tidal).not.toHaveBeenCalled();
    expect(matchProvider({}, { tidal, deezer, spotify })).toBe("t");
    expect(deezer).toHaveBeenCalledTimes(1);
  });

  it("refuses an unknown service instead of falling back to TIDAL", () => {
    const tidal = vi.fn();
    expect(() =>
      matchProvider(unknown, { tidal, deezer: vi.fn(), spotify: vi.fn() }),
    ).toThrow(/qobuz/);
    expect(tidal).not.toHaveBeenCalled();
    expect(() => playCommandFor(unknown)).toThrow(/qobuz/);
    expect(() => nextTrackCommandFor(unknown)).toThrow(/qobuz/);
  });

  it("does not take an inherited object property for a service", () => {
    const odd = { provider: "toString" as unknown as Provider };
    expect(() =>
      matchProvider(odd, { tidal: vi.fn(), deezer: vi.fn(), spotify: vi.fn() }),
    ).toThrow(/toString/);
    expect(hasKnownProvider(odd)).toBe(false);
  });
});

describe("Spotify tracks", () => {
  it("never go through the commands of another service", () => {
    const t = { provider: "spotify" as const };
    expect(() => playCommandFor(t)).toThrow(/Soloist/);
    expect(() => nextTrackCommandFor(t)).toThrow(/Soloist/);
  });

  it("are not a search source yet", () => {
    expect(resolveSearchProvider("spotify", true, true)).toBe("tidal");
  });
});

describe("hasKnownProvider", () => {
  it("accepts tagged and untagged items, rejects unknown services", () => {
    expect(hasKnownProvider({ provider: "deezer" })).toBe(true);
    expect(hasKnownProvider({})).toBe(true);
    expect(hasKnownProvider(unknown)).toBe(false);
  });

  it("keeps an unknown service apart from a TIDAL track with the same id", () => {
    expect(isSameTrack({ id: 7 }, unknown)).toBe(false);
    expect(isSameTrack(unknown, unknown)).toBe(true);
  });
});

describe("resolveSearchProvider", () => {
  it("searches Deezer by default when only Deezer is signed in", () => {
    expect(resolveSearchProvider(null, false, true)).toBe("deezer");
    expect(resolveSearchProvider("tidal", false, true)).toBe("deezer");
  });

  it("searches TIDAL when Deezer is not signed in", () => {
    expect(resolveSearchProvider("deezer", true, false)).toBe("tidal");
  });

  it("honours the user's pick when both are signed in, TIDAL otherwise", () => {
    expect(resolveSearchProvider(null, true, true)).toBe("tidal");
    expect(resolveSearchProvider("deezer", true, true)).toBe("deezer");
  });

  it("ignores a saved pick this build does not know", () => {
    expect(resolveSearchProvider(unknown.provider, true, true)).toBe("tidal");
  });
});
