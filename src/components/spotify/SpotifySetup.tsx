import { useState } from "react";
import { useAtomValue } from "jotai";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Download, KeyRound, Loader2, RefreshCw } from "lucide-react";
import {
  spotifyInstall,
  spotifySaveKey,
  spotifySetEnabled,
  spotifyStart,
} from "../../api/spotify";
import { spotifyStateAtom } from "../../atoms/spotify";
import { safeErrorMessage } from "../../lib/errorUtils";
import { useToast } from "../../contexts/ToastContext";
import Toggle from "../Toggle";
import SettingRow from "../settings/SettingRow";

const KEY_PAGE = "https://developer.spotify.com/dashboard/soloist";
const TERMS_PAGE = "https://developer.spotify.com/terms";

const card =
  "rounded-[14px] bg-th-surface border border-th-border-subtle p-5 flex flex-col gap-3";
const button =
  "self-start flex items-center gap-2 px-4 py-2 rounded-full bg-th-accent text-th-on-accent text-[13px] font-semibold hover:bg-th-accent-hover disabled:opacity-40 transition-colors";
const link =
  "text-th-accent hover:underline disabled:opacity-40 text-[12.5px] self-start";

/** Everything needed to get Spotify playing: Spotify's own player, the user's
 *  key, then choosing dsone in the Spotify app. */
export default function SpotifySetup() {
  const state = useAtomValue(spotifyStateAtom);
  const { showToast } = useToast();
  const [busy, setBusy] = useState(false);
  const [key, setKey] = useState("");

  const run = async (action: () => Promise<void>, done?: string) => {
    setBusy(true);
    try {
      await action();
      if (done) showToast(done);
    } catch (err) {
      showToast(
        safeErrorMessage(err, "Spotify: something went wrong"),
        "error",
      );
    } finally {
      setBusy(false);
    }
  };

  const open = (url: string) => void openUrl(url).catch(() => {});

  if (!state.supported) {
    return (
      <div className={card}>
        <p className="text-[13px] text-th-text-muted">
          Spotify playback needs Linux with PipeWire.
        </p>
      </div>
    );
  }

  const spinner = busy && <Loader2 size={15} className="animate-spin" />;

  return (
    <div className="flex flex-col gap-4">
      {state.error && (
        <p role="alert" className="text-[12.5px] text-th-error">
          {state.error}
        </p>
      )}

      {state.phase === "missing" && (
        <div className={card}>
          <p className="text-[14px] font-semibold text-th-text-primary">
            1. Get Spotify&apos;s player
          </p>
          <p className="text-[12.5px] text-th-text-muted">
            dsone plays Spotify through Soloist, Spotify&apos;s own player, up
            to lossless 24-bit / 44.1 kHz. It is downloaded from Spotify, needs
            Premium, and stays on this computer. By installing it you accept
            Spotify&apos;s terms.
          </p>
          <button
            className={button}
            disabled={busy}
            onClick={() => run(spotifyInstall, "Soloist is installed")}
          >
            {spinner || <Download size={15} />}
            Download from Spotify
          </button>
          <button className={link} onClick={() => open(TERMS_PAGE)}>
            Read Spotify&apos;s terms
          </button>
        </div>
      )}

      {state.phase === "needsKey" && (
        <form
          className={card}
          onSubmit={(e) => {
            e.preventDefault();
            void run(async () => {
              await spotifySaveKey(key);
              setKey("");
            }, "Key saved");
          }}
        >
          <p className="text-[14px] font-semibold text-th-text-primary">
            2. Your Soloist key
          </p>
          <p className="text-[12.5px] text-th-text-muted">
            Create it on Spotify&apos;s site with your Premium account, then
            paste it here. It is personal: never share it.
          </p>
          <button type="button" className={link} onClick={() => open(KEY_PAGE)}>
            Open the key page
          </button>
          <input
            type="password"
            autoComplete="off"
            aria-label="Soloist key"
            value={key}
            onChange={(e) => setKey(e.target.value)}
            className="bg-transparent text-th-text-primary text-[13px] px-3.5 py-2.5 rounded-lg border border-th-inset-hover focus:border-th-text-faint focus:outline-none"
          />
          <button className={button} disabled={busy || !key.trim()}>
            {spinner || <KeyRound size={15} />}
            Save the key
          </button>
        </form>
      )}

      {(state.phase === "stopped" || state.phase === "starting") && (
        <div className={card}>
          <p className="text-[13px] text-th-text-muted">
            {state.phase === "starting"
              ? "Starting Spotify…"
              : "Spotify is not running."}
          </p>
          <button
            className={button}
            disabled={busy || state.phase === "starting"}
            onClick={() => run(spotifyStart)}
          >
            {spinner || <RefreshCw size={15} />}
            Start
          </button>
        </div>
      )}

      {state.phase === "running" && !state.playback.loggedIn && (
        <div className={card}>
          <p className="text-[14px] font-semibold text-th-text-primary">
            3. Choose “{state.deviceName}” in the Spotify app
          </p>
          <p className="text-[12.5px] text-th-text-muted">
            Open Spotify on your phone or computer, on the same network, tap the
            devices button and pick this one. You only do it once.
          </p>
        </div>
      )}

      {state.phase !== "missing" && state.phase !== "needsKey" && (
        <div className="rounded-[14px] bg-th-surface border border-th-border-subtle overflow-hidden divide-y divide-th-border-subtle">
          <SettingRow
            title="Start with dsone"
            subtitle="Shows up in Spotify's list of devices as soon as dsone is open."
          >
            <button
              type="button"
              aria-label="Start Spotify with dsone"
              disabled={busy}
              onClick={() => run(() => spotifySetEnabled(!state.enabled))}
            >
              <Toggle on={state.enabled} />
            </button>
          </SettingRow>
          <SettingRow
            title={state.version ?? "Soloist"}
            subtitle={
              state.daysLeft === null
                ? "Spotify retires each version after 90 days."
                : `This version works for ${state.daysLeft} more days, then needs an update.`
            }
          >
            <button
              type="button"
              className={link}
              disabled={busy}
              onClick={() => run(spotifyInstall, "Soloist is up to date")}
            >
              Update
            </button>
          </SettingRow>
        </div>
      )}
    </div>
  );
}
