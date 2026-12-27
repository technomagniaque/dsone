import { useAtomValue } from "jotai";
import { currentTrackAtom } from "../atoms/playback";
import { currentServiceAtom } from "../atoms/service";
import { useServiceSwitch } from "../hooks/useServiceSwitch";
import { PROVIDER_LABELS, providerOf } from "../lib/provider";

/** The service that plays, which may not be the one being browsed. Opens it. */
export default function PlayingServiceBadge() {
  const track = useAtomValue(currentTrackAtom);
  const browsed = useAtomValue(currentServiceAtom);
  const show = useServiceSwitch();
  if (!track) return null;
  const service = providerOf(track);
  const elsewhere = service !== browsed;
  return (
    <button
      onClick={() => elsewhere && show(service)}
      title={
        elsewhere
          ? `Playing from ${PROVIDER_LABELS[service]}: show it`
          : `Playing from ${PROVIDER_LABELS[service]}`
      }
      className={`shrink-0 mt-0.5 px-1.5 rounded-full text-[10px] font-semibold leading-4 transition-colors ${
        elsewhere
          ? "bg-th-accent/15 text-th-accent hover:bg-th-accent/25"
          : "bg-th-hl-med text-th-text-muted cursor-default"
      }`}
    >
      {PROVIDER_LABELS[service]}
    </button>
  );
}
