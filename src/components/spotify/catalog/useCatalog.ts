import { useCallback, useEffect, useRef, useState } from "react";
import { useAtom, useSetAtom } from "jotai";
import { spotifyPlay } from "../../../api/spotify";
import {
  catalogConnection,
  catalogContains,
  catalogErrorKind,
  catalogSetSaved,
  type CatalogEntry,
  type CatalogPage,
} from "../../../api/spotifyCatalog";
import {
  catalogConnectionAtom,
  catalogSavedAtom,
} from "../../../atoms/spotifyCatalog";
import { useToast } from "../../../contexts/ToastContext";
import { useNavigation } from "../../../hooks/useNavigation";
import { safeErrorMessage } from "../../../lib/errorUtils";
import type { SpotifyCatalogPage } from "../../../types";

const FALLBACK = "Spotify did not answer";

/** Says what went wrong, and brings the "connect" step back when that is the
 *  way out. */
function useCatalogError() {
  const setConnection = useSetAtom(catalogConnectionAtom);
  return useCallback(
    (err: unknown) => {
      if (["ConsentNeeded", "NotConnected"].includes(catalogErrorKind(err)!)) {
        catalogConnection().then(setConnection, () => {});
      }
      return safeErrorMessage(err, FALLBACK);
    },
    [setConnection],
  );
}

/** One answer from the catalogue. `load` must keep its identity between
 *  renders; an answer that comes after a newer request is dropped. */
export function useCatalogData<T>(load: () => Promise<T>) {
  const explain = useCatalogError();
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let current = true;
    setData(null);
    setError(null);
    load().then(
      (v) => current && setData(v),
      (e) => current && setError(explain(e)),
    );
    return () => {
      current = false;
    };
  }, [load, attempt, explain]);

  return { data, error, retry: () => setAttempt((n) => n + 1) };
}

/** `first`, then more on request: Spotify counts every call, so nothing is
 *  fetched before it is asked for. */
export function useMorePages(
  first: CatalogPage | null,
  loadMore: (cursor: string) => Promise<CatalogPage>,
) {
  const explain = useCatalogError();
  const [more, setMore] = useState<{ of: CatalogPage; page: CatalogPage }>();
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const latest = useRef(first);
  latest.current = first;

  // Pages that followed another list are not shown under this one.
  const page = more && more.of === first ? more.page : first;

  const showMore = async () => {
    if (!first || !page?.next || loading) return;
    setLoading(true);
    setError(null);
    try {
      const next = await loadMore(page.next);
      if (latest.current === first) {
        setMore({
          of: first,
          page: { ...next, items: [...page.items, ...next.items] },
        });
      }
    } catch (e) {
      if (latest.current === first) setError(explain(e));
    } finally {
      setLoading(false);
    }
  };

  return { page, showMore, loading, error };
}

export function useCatalogActions() {
  const { showToast } = useToast();
  const { navigateTo } = useNavigation();

  /** `from`: the album or playlist it is shown in, played from there on. */
  const play = (entry: Pick<CatalogEntry, "uri">, from?: string) =>
    void spotifyPlay(entry.uri, from).then(
      (why) => why && showToast(`Playing this track only. ${why}`, "info"),
      (e) => showToast(safeErrorMessage(e, FALLBACK), "error"),
    );

  const open = (kind: string, id: string) => {
    if (kind === "album" || kind === "artist" || kind === "playlist") {
      const page: SpotifyCatalogPage = { kind, id };
      navigateTo({ type: "spotify", page });
    }
  };

  return { play, open };
}

/** Whether these are in the user's library. `known` skips the question for
 *  lists that come from the library itself. */
export function useSaved(entries: CatalogEntry[], known = false) {
  const [saved, setSaved] = useAtom(catalogSavedAtom);
  const { showToast } = useToast();
  const explain = useCatalogError();
  const uris = entries
    .filter((e) => e.playable && ["track", "album", "artist"].includes(e.kind))
    .map((e) => e.uri);
  const missing = uris.filter((u) => !(u in saved)).join(",");

  useEffect(() => {
    if (!missing) return;
    const asked = missing.split(",");
    const learn = (values: boolean[]) =>
      setSaved((prev) => ({
        // What the user changed meanwhile wins over the answer.
        ...Object.fromEntries(asked.map((u, i) => [u, values[i]])),
        ...prev,
      }));
    if (known) {
      learn(asked.map(() => true));
      return;
    }
    let current = true;
    // Without an answer there is simply no heart to click.
    catalogContains(asked).then(
      (v) => current && learn(v),
      () => {},
    );
    return () => {
      current = false;
    };
  }, [missing, known, setSaved]);

  const toggle = async (uri: string) => {
    const before = saved[uri];
    if (before === undefined) return;
    setSaved((prev) => ({ ...prev, [uri]: !before }));
    try {
      await catalogSetSaved(uri, !before);
      // The words Spotify asks for.
      if (uri.startsWith("spotify:track:")) {
        showToast(`${before ? "Removed from" : "Added to"} Liked Songs`);
      }
    } catch (e) {
      setSaved((prev) => ({ ...prev, [uri]: before }));
      showToast(explain(e), "error");
    }
  };

  return { saved, toggle };
}
