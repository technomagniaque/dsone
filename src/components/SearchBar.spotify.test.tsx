import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { Provider, createStore } from "jotai";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("../api/tidal", async (original) => ({
  ...(await original<typeof import("../api/tidal")>()),
  getSuggestions: vi.fn(),
}));

import { getSuggestions } from "../api/tidal";
import { isAuthenticatedAtom } from "../atoms/auth";
import { currentViewAtom } from "../atoms/navigation";
import { catalogQueryAtom } from "../atoms/spotifyCatalog";
import { ToastProvider } from "../contexts/ToastContext";
import SearchBar from "./SearchBar";

beforeEach(() => {
  localStorage.clear();
  vi.useFakeTimers();
  vi.mocked(getSuggestions).mockResolvedValue({
    textSuggestions: [{ query: "found on tidal", source: "suggestion" }],
    directHits: [],
  } as never);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

it("searches Spotify from its page, apart from the other services", async () => {
  localStorage.setItem("sone.svc.tidal.search-history", '["on tidal"]');
  const store = createStore();
  store.set(isAuthenticatedAtom, true);
  store.set(currentViewAtom, { type: "explore" });
  render(
    <Provider store={store}>
      <ToastProvider>
        <SearchBar />
      </ToastProvider>
    </Provider>,
  );
  const input = screen.getByRole("textbox");
  const type = (value: string) =>
    act(async () => {
      fireEvent.focus(input);
      fireEvent.change(input, { target: { value } });
      await vi.advanceTimersByTimeAsync(400);
    });
  await type("found");
  expect(screen.queryAllByText(/on tidal/).length).toBeGreaterThan(0);

  act(() => store.set(currentViewAtom, { type: "spotify" }));
  expect(screen.queryAllByText(/on tidal/)).toEqual([]);
  vi.mocked(getSuggestions).mockClear();
  await type("daft punk");
  expect(getSuggestions).not.toHaveBeenCalled();

  act(() => void fireEvent.keyDown(input, { key: "Enter" }));
  expect(store.get(catalogQueryAtom)).toBe("daft punk");
  expect(store.get(currentViewAtom)).toMatchObject({ type: "spotify" });
  expect(localStorage.getItem("sone.svc.spotify.search-history")).toBe(
    '["daft punk"]',
  );
  expect(localStorage.getItem("sone.svc.tidal.search-history")).toBe(
    '["on tidal"]',
  );
});
