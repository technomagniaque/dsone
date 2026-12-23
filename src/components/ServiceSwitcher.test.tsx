import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { Provider, createStore } from "jotai";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
}));

import { invoke } from "@tauri-apps/api/core";
import { isAuthenticatedAtom } from "../atoms/auth";
import { deezerUserAtom } from "../atoms/deezer";
import { currentViewAtom } from "../atoms/navigation";
import {
  currentTrackAtom,
  isPlayingAtom,
  queueAtom,
  volumeAtom,
} from "../atoms/playback";
import { connectedServicesAtom, currentServiceAtom } from "../atoms/service";
import { EMPTY_SPOTIFY_STATE, spotifyStateAtom } from "../atoms/spotify";
import { useServiceMemory } from "../hooks/useServiceSwitch";
import type { AppView, Track } from "../types";
import PlayingServiceBadge from "./PlayingServiceBadge";
import ServiceSwitcher from "./ServiceSwitcher";

const deezerUser = {
  id: 1,
  name: "D",
  canStreamHq: true,
  canStreamLossless: true,
};
const track = { id: 1, title: "T", provider: "deezer" } as unknown as Track;

function Memory() {
  useServiceMemory();
  return null;
}

function setup() {
  const store = createStore();
  store.set(isAuthenticatedAtom, true);
  store.set(deezerUserAtom, deezerUser);
  render(
    <Provider store={store}>
      <Memory />
      <ServiceSwitcher collapsed={false} />
      <PlayingServiceBadge />
    </Provider>,
  );
  const go = (view: AppView) => act(() => store.set(currentViewAtom, view));
  const click = (name: RegExp) =>
    act(async () => {
      fireEvent.click(screen.getByRole("button", { name }));
    });
  return { store, go, click };
}

describe("ServiceSwitcher", () => {
  afterEach(cleanup);
  beforeEach(() => {
    localStorage.clear();
    vi.mocked(invoke).mockClear();
  });

  it("brings each service back to the page it was left on", async () => {
    const { store, go, click } = setup();
    go({ type: "explore" });
    await click(/^Deezer,/);
    expect(store.get(currentViewAtom)).toMatchObject({ type: "deezerHome" });
    go({ type: "deezerFlow" });
    await click(/^TIDAL,/);
    expect(store.get(currentViewAtom)).toMatchObject({ type: "explore" });
    await click(/^Deezer,/);
    expect(store.get(currentViewAtom)).toMatchObject({ type: "deezerFlow" });
    expect(store.get(currentServiceAtom)).toBe("deezer");
    // The service already shown goes home.
    await click(/^Deezer,/);
    expect(store.get(currentViewAtom)).toMatchObject({ type: "deezerHome" });
  });

  it("never touches what plays", async () => {
    const { store, click } = setup();
    act(() => {
      store.set(currentTrackAtom, track);
      store.set(queueAtom, [track]);
      store.set(isPlayingAtom, true);
      store.set(volumeAtom, 0.4);
    });
    await click(/^TIDAL,/);
    await click(/^Deezer,/);
    await click(/^TIDAL,/);
    expect(invoke).not.toHaveBeenCalled();
    expect(store.get(currentTrackAtom)).toBe(track);
    expect(store.get(queueAtom)).toEqual([track]);
    expect(store.get(isPlayingAtom)).toBe(true);
    expect(store.get(volumeAtom)).toBe(0.4);
    screen.getByRole("button", { name: "Deezer, connected, playing" });
  });

  it("names the service that plays while another is browsed", async () => {
    const { store, go, click } = setup();
    act(() => store.set(currentTrackAtom, track));
    go({ type: "explore" });
    await click(/^Deezer$/);
    expect(store.get(currentServiceAtom)).toBe("deezer");
  });

  it("offers Spotify only where it can run, and tells when it is not set up", () => {
    const { store } = setup();
    expect(screen.queryByRole("button", { name: /Spotify/ })).toBeNull();
    const spotify = { ...EMPTY_SPOTIFY_STATE, supported: true, enabled: true };
    act(() => store.set(spotifyStateAtom, spotify));
    screen.getByRole("button", { name: "Spotify, not connected" });
    act(() => store.set(spotifyStateAtom, { ...spotify, phase: "stopped" }));
    expect(store.get(connectedServicesAtom)).toContain("spotify");
  });

  it("falls back to a connected service when the shown one signs out", () => {
    const { store, go } = setup();
    go({ type: "explore" });
    act(() => {
      store.set(isAuthenticatedAtom, false);
      store.set(currentViewAtom, { type: "home" });
    });
    expect(store.get(currentServiceAtom)).toBe("deezer");
  });
});
