import {
  act,
  cleanup,
  render,
  renderHook,
  screen,
} from "@testing-library/react";
import { Provider, createStore } from "jotai";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("./settings/PlaybackTab", () => ({ default: () => null }));

import { isAuthenticatedAtom } from "../atoms/auth";
import { deezerUserAtom } from "../atoms/deezer";
import { currentViewAtom } from "../atoms/navigation";
import {
  availableServicesAtom,
  currentServiceAtom,
  lastServiceAtom,
} from "../atoms/service";
import { EMPTY_SPOTIFY_STATE, spotifyStateAtom } from "../atoms/spotify";
import { useServiceSwitch } from "../hooks/useServiceSwitch";
import ServiceSwitcher from "./ServiceSwitcher";
import SettingsSheet from "./settings/SettingsSheet";

/** A build that cannot offer Spotify, after one that did. */
function setup(supported = false) {
  const store = createStore();
  store.set(isAuthenticatedAtom, true);
  store.set(deezerUserAtom, {
    id: 1,
    name: "D",
    canStreamHq: true,
    canStreamLossless: true,
  });
  store.set(lastServiceAtom, "spotify");
  store.set(spotifyStateAtom, {
    ...EMPTY_SPOTIFY_STATE,
    supported,
    enabled: true,
    phase: "stopped",
  });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <Provider store={store}>{children}</Provider>
  );
  return { store, wrapper };
}

describe("dsone without Spotify", () => {
  beforeEach(() => localStorage.clear());
  afterEach(cleanup);

  it("opens on another service, even if Spotify was shown last", () => {
    const { store } = setup();
    expect(store.get(availableServicesAtom)).toEqual(["tidal", "deezer"]);
    expect(store.get(currentServiceAtom)).toBe("tidal");
  });

  it("does not switch to it", () => {
    const { store, wrapper } = setup();
    const { result } = renderHook(() => useServiceSwitch(), { wrapper });
    act(() => result.current("deezer"));
    const view = store.get(currentViewAtom);
    act(() => result.current("spotify"));
    expect(store.get(currentViewAtom)).toEqual(view);
  });

  it("does not name it in the sidebar nor in the settings", () => {
    const { wrapper } = setup();
    render(
      <>
        <ServiceSwitcher collapsed={false} />
        <SettingsSheet open onClose={() => {}} />
      </>,
      { wrapper },
    );
    expect(screen.queryAllByRole("button", { name: /Spotify/ })).toEqual([]);
    expect(screen.getAllByRole("button", { name: /Deezer/ })).toHaveLength(2);
  });

  it("offers it in both places when the build has it", () => {
    const { wrapper } = setup(true);
    render(
      <>
        <ServiceSwitcher collapsed={false} />
        <SettingsSheet open onClose={() => {}} />
      </>,
      { wrapper },
    );
    expect(screen.getAllByRole("button", { name: /Spotify/ })).toHaveLength(2);
  });
});
