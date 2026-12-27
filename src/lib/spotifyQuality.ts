import type { SourceQuality } from "../types";

/** Spotify's five levels, as its help page gives them. Soloist reports the
 *  level, never the codec nor the exact bitrate; the Spotify app itself names
 *  FLAC for lossless. */
export const SPOTIFY_TIERS = [
  { tier: "low", name: "Low", detail: "~24 kbit/s" },
  { tier: "normal", name: "Normal", detail: "~96 kbit/s" },
  { tier: "high", name: "High", detail: "~160 kbit/s" },
  { tier: "very_high", name: "Very high", detail: "~320 kbit/s" },
  {
    tier: "lossless",
    name: "Lossless",
    detail: "up to 24-bit / 44.1 kHz, FLAC equivalent",
  },
] as const;

/** What to show for a level, everywhere in dsone. */
export function spotifyQuality(
  tier: string,
  bitDepth: number | null,
): SourceQuality {
  const known = SPOTIFY_TIERS.find((t) => t.tier === tier);
  if (!known) {
    const name = "QUALITY NOT REPORTED";
    return { tier: "unknown", name, detail: "", text: name, lossy: null };
  }
  const name = known.name.toUpperCase();
  if (known.tier !== "lossless") {
    const { detail } = known;
    return { tier, name, detail, text: `${name} · ${detail}`, lossy: true };
  }
  const short = bitDepth ? `${bitDepth}-BIT` : "bit depth pending";
  const detail = bitDepth ? `${short}/44.1 kHz · FLAC` : short;
  return {
    tier,
    name,
    detail,
    short,
    text: `${name} · ${detail}`,
    lossy: false,
  };
}
