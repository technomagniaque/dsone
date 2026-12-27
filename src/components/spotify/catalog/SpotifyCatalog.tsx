import { useCallback, useEffect, useState } from "react";
import { useAtom, useSetAtom } from "jotai";
import { Search } from "lucide-react";
import {
  catalogConnection,
  catalogDisconnect,
  catalogSaved,
  catalogSearch,
  type CatalogKind,
} from "../../../api/spotifyCatalog";
import {
  catalogConnectionAtom,
  catalogQueryAtom,
  catalogSavedAtom,
  catalogTabAtom,
  type LibraryTab,
} from "../../../atoms/spotifyCatalog";
import { useToast } from "../../../contexts/ToastContext";
import { saveSearchHistory } from "../../../lib/searchHistory";
import { safeErrorMessage } from "../../../lib/errorUtils";
import ConnectLibrary from "./ConnectLibrary";
import { EntryList, Failure, Loading } from "./parts";
import { useCatalogData } from "./useCatalog";

const TABS: { kind: LibraryTab; label: string; empty: string }[] = [
  { kind: "playlist", label: "Playlists", empty: "No playlists yet." },
  { kind: "track", label: "Songs", empty: "No saved songs yet." },
  { kind: "album", label: "Albums", empty: "No saved albums yet." },
  { kind: "artist", label: "Artists", empty: "You follow no artists yet." },
];
const KINDS: CatalogKind[] = ["track", "album", "artist", "playlist"];
const HEADINGS = ["Songs", "Albums", "Artists", "Playlists"];

function SearchResults({ query }: { query: string }) {
  const load = useCallback(() => catalogSearch(query, KINDS), [query]);
  const { data, error, retry } = useCatalogData(load);
  if (error) return <Failure message={error} onRetry={retry} />;
  if (!data) return <Loading />;
  if (data.every((p) => p.items.length === 0)) {
    return (
      <p className="text-[13px] text-th-text-muted">
        Nothing on Spotify for “{query}”.
      </p>
    );
  }
  return (
    <div className="flex flex-col gap-8">
      {data.map(
        (page, i) =>
          page.items.length > 0 && (
            <section key={KINDS[i]} aria-label={HEADINGS[i]}>
              <h3 className="text-[15px] font-bold text-th-text-primary mb-3">
                {HEADINGS[i]}
              </h3>
              <EntryList
                first={page}
                empty=""
                loadMore={(cursor) =>
                  catalogSearch(query, [KINDS[i]], cursor).then((p) => p[0])
                }
              />
            </section>
          ),
      )}
    </div>
  );
}

function LibraryList({ tab }: { tab: (typeof TABS)[number] }) {
  const { kind, empty } = tab;
  const load = useCallback(() => catalogSaved(kind, null), [kind]);
  const { data, error, retry } = useCatalogData(load);
  if (error) return <Failure message={error} onRetry={retry} />;
  if (!data) return <Loading />;
  return (
    <EntryList
      first={data}
      empty={empty}
      fromLibrary
      loadMore={(cursor) => catalogSaved(kind, cursor)}
    />
  );
}

/** Keeps the connection known to the page that uses it. */
export function useCatalogConnection() {
  const [connection, setConnection] = useAtom(catalogConnectionAtom);
  useEffect(() => {
    catalogConnection().then(setConnection, () => {});
  }, [setConnection]);
  return connection;
}

/** Search and the user's library, on Spotify's page only: these results never
 *  join those of another service. */
export default function SpotifyCatalog() {
  const connection = useCatalogConnection();
  const setConnection = useSetAtom(catalogConnectionAtom);
  const setSaved = useSetAtom(catalogSavedAtom);
  const { showToast } = useToast();
  const [tab, setTab] = useAtom(catalogTabAtom);
  const [query, setQuery] = useAtom(catalogQueryAtom);
  const [text, setText] = useState(query);
  // A search may also come from the bar at the top of the window.
  useEffect(() => setText(query), [query]);

  if (!connection) return null;
  if (!connection.connected || connection.consentNeeded) {
    return <ConnectLibrary />;
  }

  const disconnect = () =>
    catalogDisconnect().then(
      (c) => {
        // Like signing out of TIDAL or Deezer.
        saveSearchHistory("spotify", []);
        setSaved({});
        setQuery("");
        setConnection(c);
      },
      (e) => showToast(safeErrorMessage(e, "Not disconnected"), "error"),
    );

  return (
    <section aria-label="Spotify catalog" className="flex flex-col gap-5">
      {/* On submit, not while typing: Spotify counts every request. */}
      <form
        role="search"
        className="relative max-w-[600px]"
        onSubmit={(e) => {
          e.preventDefault();
          setQuery(text.trim());
        }}
      >
        <Search
          size={16}
          className="absolute left-3.5 top-1/2 -translate-y-1/2 text-th-text-disabled pointer-events-none"
        />
        <input
          type="search"
          aria-label="Search Spotify"
          placeholder="Search Spotify, then press Enter"
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            if (!e.target.value) setQuery("");
          }}
          className="w-full bg-th-inset text-th-text-primary text-[13px] pl-10 pr-4 py-2.5 rounded-full focus:outline-none"
        />
      </form>

      {query ? (
        <SearchResults query={query} />
      ) : (
        <>
          <div className="flex items-center gap-2">
            {TABS.map((t) => (
              <button
                key={t.kind}
                aria-pressed={t.kind === tab}
                onClick={() => setTab(t.kind)}
                className={`px-4 py-1.5 rounded-full text-[12.5px] ${
                  t.kind === tab
                    ? "bg-th-accent text-th-on-accent font-semibold"
                    : "bg-th-button text-th-text-primary hover:bg-th-button-hover"
                }`}
              >
                {t.label}
              </button>
            ))}
            <button
              className="ml-auto text-[12px] text-th-text-muted hover:underline"
              onClick={() => void disconnect()}
            >
              Disconnect library
            </button>
          </div>
          <LibraryList key={tab} tab={TABS.find((t) => t.kind === tab)!} />
        </>
      )}
    </section>
  );
}
