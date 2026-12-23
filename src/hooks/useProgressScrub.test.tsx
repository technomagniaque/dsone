import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { Provider, createStore } from "jotai";
import { currentTrackAtom } from "../atoms/playback";
import type { Track } from "../types";
import { useProgressScrub } from "./useProgressScrub";

const seekTo = vi.fn(() => Promise.resolve());

vi.mock("./usePlaybackActions", () => ({
  usePlaybackActions: () => ({ seekTo }),
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(() => Promise.resolve(0)),
}));

function Bar(props: {
  onDragChange: (dragging: boolean) => void;
  onDragEnd: () => void;
}) {
  const { progressRef, handleProgressMouseDown, isDragging } =
    useProgressScrub(props);
  return (
    <div
      ref={progressRef}
      data-testid="bar"
      data-dragging={isDragging}
      onMouseDown={handleProgressMouseDown}
    />
  );
}

function setup(track: Partial<Track> | null) {
  const store = createStore();
  store.set(currentTrackAtom, track as Track | null);
  const onDragChange = vi.fn();
  const onDragEnd = vi.fn();
  const { getByTestId } = render(
    <Provider store={store}>
      <Bar onDragChange={onDragChange} onDragEnd={onDragEnd} />
    </Provider>,
  );
  const bar = getByTestId("bar");
  bar.getBoundingClientRect = () =>
    ({ left: 0, width: 200, top: 0, height: 4 }) as DOMRect;
  return { bar, onDragChange, onDragEnd };
}

beforeEach(() => seekTo.mockClear());
afterEach(cleanup);

describe("useProgressScrub", () => {
  it("reports the drag to its parent and seeks once, on release", async () => {
    const { bar, onDragChange, onDragEnd } = setup({ id: 1, duration: 100 });

    fireEvent.mouseDown(bar, { clientX: 20 });
    expect(onDragChange.mock.calls).toEqual([[true]]);
    expect(bar.dataset.dragging).toBe("true");

    fireEvent.mouseMove(document, { clientX: 80 });
    expect(seekTo).not.toHaveBeenCalled();

    await act(async () => {
      fireEvent.mouseUp(document, { clientX: 100 });
    });
    expect(onDragChange.mock.calls).toEqual([[true], [false]]);
    expect(onDragEnd).toHaveBeenCalledTimes(1);
    expect(seekTo.mock.calls).toEqual([[50]]);

    fireEvent.mouseUp(document, { clientX: 150 });
    expect(seekTo).toHaveBeenCalledTimes(1);
  });

  it("does nothing without a track", () => {
    const { bar, onDragChange } = setup(null);
    fireEvent.mouseDown(bar, { clientX: 20 });
    expect(onDragChange).not.toHaveBeenCalled();
  });
});
