import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
} from "@testing-library/react";
import { Provider, createStore } from "jotai";
import { invoke } from "@tauri-apps/api/core";
import type { ComponentProps, PropsWithChildren } from "react";
import DeezerSidebarSection from "./DeezerSidebarSection";
import { ToastProvider } from "../../contexts/ToastContext";
import { usePlaybackActions } from "../../hooks/usePlaybackActions";
import { deezerPlaylistsVersionAtom } from "../../atoms/deezer";
import { playlistSortAtom } from "../../atoms/favorites";
import type { Track } from "../../types";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const TITLES = ["Garage", "Été", "Workout", "Undated"];
let playlists: { uuid: string; title: string; lastUpdated?: string }[];
let playFails = false;

beforeEach(() => {
  localStorage.clear();
  playFails = false;
  playlists = [
    { uuid: "1", title: "Garage", lastUpdated: "2026-05-01 08:00:00" },
    { uuid: "4", title: "Undated" },
    { uuid: "2", title: "Workout", lastUpdated: "2026-07-01 08:00:00" },
    { uuid: "3", title: "Été", lastUpdated: "2026-06-01 08:00:00" },
  ];
  vi.mocked(invoke).mockImplementation(async (cmd: string) => {
    if (cmd === "deezer_get_user_playlists") return playlists;
    if (cmd === "play_deezer_track") {
      if (playFails) throw new Error("nope");
      return { url: "x" };
    }
    return undefined;
  });
});
afterEach(cleanup);

function mount() {
  const store = createStore();
  const props = {
    collapsed: false,
    fill: true,
  } as ComponentProps<typeof DeezerSidebarSection>;
  const wrapper = ({ children }: PropsWithChildren) => (
    <Provider store={store}>
      <ToastProvider>{children}</ToastProvider>
    </Provider>
  );
  render(<DeezerSidebarSection {...props} />, { wrapper });
  return { store, wrapper };
}

/** Titles of the rows, top to bottom. */
const rows = () =>
  screen
    .getAllByRole("button")
    .map((b) => b.getAttribute("title") ?? "")
    .filter((t) => TITLES.includes(t) || t.endsWith("(Deezer)"))
    .map((t) => t.replace(" (Deezer)", ""));
const shows = (...titles: string[]) =>
  waitFor(() => expect(rows()).toEqual(["Flow", "Loved Tracks", ...titles]));

const pick = (label: string) => {
  fireEvent.click(screen.getByTitle(/^Sort by:/));
  fireEvent.click(
    screen.getByRole("button", { name: new RegExp(`^${label}`) }),
  );
};

const play = (id: string, wrapper: ReturnType<typeof mount>["wrapper"]) => {
  const { result } = renderHook(() => usePlaybackActions(), { wrapper });
  return act(async () => {
    const track = { id: 9, title: "T", provider: "deezer" } as Track;
    await result.current.playAllFromSource([track], {
      source: { type: "deezer-playlist", id, name: "P", allTracks: [track] },
    });
  });
};

describe("Deezer sidebar playlist order", () => {
  it("shows the last modified first by default", async () => {
    mount();
    await shows("Workout", "Été", "Garage", "Undated");
    expect(screen.getByTitle("Sort by: Last modified")).toBeTruthy();
  });

  it("offers the three orders and reverses on a second click", async () => {
    mount();
    await shows("Workout", "Été", "Garage", "Undated");
    pick("Last modified");
    await shows("Garage", "Été", "Workout", "Undated");
    pick("Name");
    await shows("Été", "Garage", "Undated", "Workout");
    pick("Name");
    await shows("Workout", "Undated", "Garage", "Été");
  });

  it("moves a playlist up as soon as it is played", async () => {
    const { wrapper } = mount();
    await shows("Workout", "Été", "Garage", "Undated");
    pick("Last played");
    await shows("Été", "Garage", "Undated", "Workout");
    await play("1", wrapper);
    await shows("Garage", "Été", "Undated", "Workout");
  });

  it("does not count a playlist that failed to start", async () => {
    const { wrapper } = mount();
    await shows("Workout", "Été", "Garage", "Undated");
    pick("Last played");
    playFails = true;
    await play("1", wrapper);
    await shows("Été", "Garage", "Undated", "Workout");
  });

  it("follows a change made to a playlist", async () => {
    const { store } = mount();
    await shows("Workout", "Été", "Garage", "Undated");
    playlists = playlists.map((p) =>
      p.uuid === "1" ? { ...p, lastUpdated: "2026-12-01 08:00:00" } : p,
    );
    act(() => store.set(deezerPlaylistsVersionAtom, (v) => v + 1));
    await shows("Garage", "Workout", "Été", "Undated");
  });

  it("keeps the choice after a restart, apart from TIDAL's", async () => {
    mount();
    await shows("Workout", "Été", "Garage", "Undated");
    pick("Name");
    await shows("Été", "Garage", "Undated", "Workout");
    cleanup();
    const { store } = mount();
    await shows("Été", "Garage", "Undated", "Workout");
    expect(store.get(playlistSortAtom).order).toBe("DATE_UPDATED");
    expect(localStorage.getItem("sone.playlistSort.v1")).toBeNull();
  });

  it("has no sort button on the other tabs", async () => {
    mount();
    await shows("Workout", "Été", "Garage", "Undated");
    fireEvent.click(screen.getByRole("button", { name: "Albums" }));
    expect(screen.queryByTitle(/^Sort by:/)).toBeNull();
  });
});
