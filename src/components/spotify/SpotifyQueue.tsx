import { useAtomValue } from "jotai";
import { spotifyLink } from "../../api/spotify";
import { spotifyStateAtom } from "../../atoms/spotify";
import { spotifyArtists, spotifyTitle } from "../../lib/spotifySession";
import { SpotifyLink } from "./catalog/parts";

/** What Spotify plays next. The list belongs to Spotify: it is changed in its
 *  app, and never mixes with the TIDAL or Deezer queue. */
export default function SpotifyQueue() {
  const { upcoming } = useAtomValue(spotifyStateAtom).playback;
  if (upcoming.length === 0) {
    return (
      <p className="text-[13px] text-th-text-muted">
        Nothing else in Spotify&apos;s queue.
      </p>
    );
  }
  return (
    <section>
      <h2 className="text-[13px] font-bold text-th-text-secondary mb-3">
        Next on Spotify
      </h2>
      <ol className="flex flex-col gap-0.5">
        {upcoming.map((t, i) => (
          <li
            key={`${t.uri}-${i}`}
            className="flex items-center gap-3 px-2 py-2"
          >
            <span className="w-10 h-10 shrink-0 rounded bg-th-inset overflow-hidden">
              {t.cover && (
                <img src={t.cover} alt="" className="w-full h-full" />
              )}
            </span>
            <span className="flex-1 min-w-0">
              <span className="block text-[13px] text-th-text-primary truncate">
                {spotifyTitle(t)}
              </span>
              <span className="block text-[12px] text-th-text-muted truncate">
                {spotifyArtists(t)}
              </span>
            </span>
            <SpotifyLink entry={{ name: t.name, link: spotifyLink(t.uri) }} />
          </li>
        ))}
      </ol>
    </section>
  );
}
