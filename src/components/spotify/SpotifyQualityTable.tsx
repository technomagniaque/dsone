import { useAtomValue } from "jotai";
import { spotifyStateAtom } from "../../atoms/spotify";
import { SPOTIFY_TIERS, spotifyQuality } from "../../lib/spotifyQuality";

/** Spotify's five levels, the one playing marked. */
export default function SpotifyQualityTable() {
  const { playback, deviceName } = useAtomValue(spotifyStateAtom);
  const { tier, bitDepth } = playback.quality;
  const now = playback.item ? spotifyQuality(tier, bitDepth) : null;
  return (
    <section aria-label="Spotify quality" className="max-w-[480px] text-[12px]">
      <h2 className="text-[13px] font-bold text-th-text-secondary mb-2">
        Spotify quality
      </h2>
      <ul className="rounded-md border border-th-border-subtle overflow-hidden">
        {SPOTIFY_TIERS.map((t) => {
          const current = now?.tier === t.tier;
          return (
            <li
              key={t.tier}
              aria-current={current || undefined}
              className={`flex justify-between gap-3 px-3 py-1.5 ${
                current
                  ? "bg-th-accent text-th-on-accent font-semibold"
                  : "text-th-text-muted"
              }`}
            >
              <span className="shrink-0">{t.name}</span>
              <span className="text-right">
                {current && t.tier === "lossless" ? now.detail : t.detail}
              </span>
            </li>
          );
        })}
      </ul>
      {now?.lossy === null && (
        <p className="mt-2 text-th-text-muted">Quality not reported.</p>
      )}
      {now?.lossy === false && !bitDepth && (
        <p className="mt-2 text-th-text-muted">Bit depth not known yet.</p>
      )}
      {now?.lossy && (
        <p className="mt-2 text-th-text-muted">
          For lossless: in the Spotify app, open the devices icon, then the
          quality settings of {deviceName || "dsone"}, and choose Lossless.
        </p>
      )}
      <p className="mt-1 text-[11px] text-th-text-faint">
        Bitrates are Spotify&apos;s own figures. Soloist reports the level, not
        the codec.
      </p>
    </section>
  );
}
