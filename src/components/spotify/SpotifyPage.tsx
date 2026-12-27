import { useState } from "react";
import { useAtomValue } from "jotai";
import { Play } from "lucide-react";
import { spotifyLink, spotifyPlay, spotifyResume } from "../../api/spotify";
import { currentViewAtom } from "../../atoms/navigation";
import { spotifyStateAtom } from "../../atoms/spotify";
import { useToast } from "../../contexts/ToastContext";
import { safeErrorMessage } from "../../lib/errorUtils";
import {
  qualityLabel,
  spotifyArtists,
  spotifyTitle,
} from "../../lib/spotifySession";
import PageContainer from "../PageContainer";
import SpotifySetup from "./SpotifySetup";
import SpotifyQualityTable from "./SpotifyQualityTable";
import SpotifyQueue from "./SpotifyQueue";
import SpotifyCatalog from "./catalog/SpotifyCatalog";
import { SpotifyLink } from "./catalog/parts";
import SpotifyDetail from "./catalog/SpotifyDetail";

/** Spotify's place in dsone: what plays, what follows, and a box for links. */
export default function SpotifyPage() {
  const state = useAtomValue(spotifyStateAtom);
  const { showToast } = useToast();
  const [url, setUrl] = useState("");
  const view = useAtomValue(currentViewAtom);
  const { playback } = state;
  const ready = state.phase === "running" && playback.loggedIn;

  const run = (action: Promise<unknown>) =>
    action.catch((err) =>
      showToast(safeErrorMessage(err, "Spotify did not answer"), "error"),
    );

  if (view.type === "spotify" && view.page) {
    const { kind, id } = view.page;
    return <SpotifyDetail key={`${kind}:${id}`} page={view.page} />;
  }

  return (
    <PageContainer className="px-6 py-6">
      <h1 className="text-[28px] font-extrabold text-th-text-primary mb-6">
        Spotify
      </h1>
      {!ready ? (
        <div className="max-w-[600px] flex flex-col gap-8">
          <SpotifySetup />
          <SpotifyQualityTable />
        </div>
      ) : (
        <div className="flex flex-col gap-8">
          <form
            className="flex gap-2 max-w-[600px]"
            onSubmit={(e) => {
              e.preventDefault();
              void run(spotifyPlay(url).then(() => setUrl("")));
            }}
          >
            <input
              type="text"
              aria-label="Spotify link"
              placeholder="Paste a Spotify link: track, album, playlist"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              className="flex-1 bg-th-inset text-th-text-primary text-[13px] px-4 py-2.5 rounded-full focus:outline-none"
            />
            <button
              disabled={!url.trim()}
              className="px-5 rounded-full bg-th-accent text-th-on-accent text-[13px] font-semibold disabled:opacity-40"
            >
              Play
            </button>
          </form>

          {playback.item ? (
            <section className="flex items-center gap-5">
              {playback.item.cover && (
                <img
                  src={playback.item.cover}
                  alt=""
                  className="w-40 h-40 rounded-lg object-contain"
                />
              )}
              <div className="min-w-0">
                <p className="text-[20px] font-bold text-th-text-primary truncate">
                  {spotifyTitle(playback.item)}
                </p>
                <p className="text-[14px] text-th-text-secondary truncate">
                  {spotifyArtists(playback.item)}
                </p>
                <p className="text-[12.5px] text-th-text-muted mt-2">
                  {qualityLabel(state)}
                </p>
                <div className="mt-2">
                  <SpotifyLink
                    label
                    entry={{
                      name: playback.item.name,
                      link: spotifyLink(playback.item.uri),
                    }}
                  />
                </div>
                {!state.active && (
                  <button
                    onClick={() => void run(spotifyResume())}
                    className="mt-3 flex items-center gap-2 px-4 py-2 rounded-full bg-th-accent text-th-on-accent text-[13px] font-semibold"
                  >
                    <Play size={15} fill="currentColor" />
                    Continue here
                  </button>
                )}
              </div>
            </section>
          ) : (
            <p className="text-[13px] text-th-text-muted">
              Pick something in the Spotify app and choose “{state.deviceName}”,
              or paste a link above.
            </p>
          )}
          <SpotifyQualityTable />
          <SpotifyCatalog />
          <SpotifyQueue />
        </div>
      )}
    </PageContainer>
  );
}
