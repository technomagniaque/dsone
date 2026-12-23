import { useEffect, useRef, useState } from "react";
import { useAtom, useSetAtom } from "jotai";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Library, Loader2 } from "lucide-react";
import {
  catalogCancel,
  catalogConnect,
  catalogErrorKind,
} from "../../../api/spotifyCatalog";
import {
  catalogConnectionAtom,
  catalogSavedAtom,
} from "../../../atoms/spotifyCatalog";
import { safeErrorMessage } from "../../../lib/errorUtils";
import { accentButton } from "./parts";

const DASHBOARD = "https://developer.spotify.com/dashboard";

/** Optional step: search and the user's library need the user's own app on
 *  Spotify's site. Playing does not. */
export default function ConnectLibrary() {
  const [connection, setConnection] = useAtom(catalogConnectionAtom);
  const setSaved = useSetAtom(catalogSavedAtom);
  const [clientId, setClientId] = useState(connection?.clientId ?? "");
  const [waiting, setWaiting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const waitingRef = useRef(false);
  waitingRef.current = waiting;

  // Leaving the page gives the sign-in up: nothing would show its result.
  useEffect(
    () => () => {
      if (waitingRef.current) void catalogCancel().catch(() => {});
    },
    [],
  );

  const connect = async () => {
    setWaiting(true);
    setError(null);
    try {
      const next = await catalogConnect(clientId.trim());
      // Maybe another account than before.
      setSaved({});
      setConnection(next);
    } catch (e) {
      if (catalogErrorKind(e) !== "Cancelled") {
        setError(safeErrorMessage(e, "Spotify did not answer"));
      }
    } finally {
      setWaiting(false);
    }
  };

  return (
    <form
      className="max-w-[600px] rounded-[14px] bg-th-surface border border-th-border-subtle p-5 flex flex-col gap-3"
      onSubmit={(e) => {
        e.preventDefault();
        void connect();
      }}
    >
      <p className="text-[14px] font-semibold text-th-text-primary">
        Connect your library
      </p>
      <p className="text-[12.5px] text-th-text-muted">
        {connection?.consentNeeded
          ? "Spotify needs your permission again. It asks at least every six months."
          : "Optional. Search Spotify and open your playlists, albums and favorites here. Everything else works without it."}
      </p>
      <ol className="list-decimal pl-5 flex flex-col gap-1.5 text-[12.5px] text-th-text-muted">
        <li>
          On{" "}
          <button
            type="button"
            className="text-th-accent hover:underline"
            onClick={() => void openUrl(DASHBOARD).catch(() => {})}
          >
            Spotify&apos;s developer site
          </button>
          , create an app with your Premium account and tick “Web API”.
        </li>
        <li>
          As its redirect URI, enter{" "}
          <code className="select-all text-th-text-primary">
            {connection?.redirectUri}
          </code>
        </li>
        <li>Copy its Client ID here. The secret is not needed.</li>
      </ol>
      <input
        type="text"
        autoComplete="off"
        spellCheck={false}
        aria-label="Client ID"
        placeholder="Client ID"
        value={clientId}
        disabled={waiting}
        onChange={(e) => setClientId(e.target.value)}
        className="bg-transparent text-th-text-primary text-[13px] px-3.5 py-2.5 rounded-lg border border-th-inset-hover focus:border-th-text-faint focus:outline-none"
      />
      {error && (
        <p role="alert" className="text-[12.5px] text-th-error">
          {error}
        </p>
      )}
      <div className="flex items-center gap-4">
        <button className={accentButton} disabled={waiting || !clientId.trim()}>
          {waiting ? (
            <Loader2 size={15} className="animate-spin" />
          ) : (
            <Library size={15} />
          )}
          {waiting ? "Answer in your browser…" : "Connect"}
        </button>
        {waiting && (
          <button
            type="button"
            className="text-[12.5px] text-th-text-muted hover:underline"
            onClick={() => void catalogCancel().catch(() => {})}
          >
            Cancel
          </button>
        )}
      </div>
    </form>
  );
}
