import { AudioLines } from "lucide-react";
import { useAtomValue } from "jotai";
import { currentTrackAtom, isPlayingAtom } from "../atoms/playback";
import {
  availableServicesAtom,
  connectedServicesAtom,
  currentServiceAtom,
} from "../atoms/service";
import { useServiceSwitch } from "../hooks/useServiceSwitch";
import { PROVIDER_LABELS, providerOf } from "../lib/provider";
import {
  formatCombo,
  shortcutsAtom,
  type ActionId,
  type KeyCombo,
} from "../lib/shortcuts";
import type { Provider } from "../types";

const SHORTCUT_OF: Record<Provider, ActionId> = {
  tidal: "showTidal",
  deezer: "showDeezer",
  spotify: "showSpotify",
};

/** Chooses the service to browse. What plays goes on playing. */
export default function ServiceSwitcher({ collapsed }: { collapsed: boolean }) {
  const services = useAtomValue(availableServicesAtom);
  const connected = useAtomValue(connectedServicesAtom);
  const current = useAtomValue(currentServiceAtom);
  const track = useAtomValue(currentTrackAtom);
  const isPlaying = useAtomValue(isPlayingAtom);
  const bindings = useAtomValue(shortcutsAtom);
  const show = useServiceSwitch();

  return (
    <div
      role="group"
      aria-label="Music service"
      className={`mx-2 mt-3 p-1 flex gap-1 rounded-lg bg-th-inset ${
        collapsed ? "flex-col" : ""
      }`}
    >
      {services.map((service) => {
        const label = PROVIDER_LABELS[service];
        const signedIn = connected.includes(service);
        const playing = isPlaying && !!track && providerOf(track) === service;
        const combo: KeyCombo | null = bindings[SHORTCUT_OF[service]] ?? null;
        return (
          <button
            key={service}
            onClick={() => show(service)}
            aria-pressed={current === service}
            aria-label={`${label}, ${signedIn ? "connected" : "not connected"}${playing ? ", playing" : ""}`}
            title={[
              label,
              signedIn ? "connected" : "not connected",
              combo && formatCombo(combo),
            ]
              .filter(Boolean)
              .join(" · ")}
            className={`flex-1 min-w-0 flex items-center justify-center gap-1.5 px-1.5 py-1.5 rounded-md text-xs font-semibold transition-colors duration-150 ${
              current === service
                ? "bg-th-accent/15 text-th-accent"
                : signedIn
                  ? "text-th-text-secondary hover:text-th-text-primary hover:bg-th-border-subtle"
                  : "text-th-text-faint hover:text-th-text-primary hover:bg-th-border-subtle"
            }`}
          >
            {playing ? (
              <AudioLines size={12} className="shrink-0 text-th-accent" />
            ) : (
              <span
                className={`shrink-0 w-1.5 h-1.5 rounded-full ${
                  signedIn ? "bg-th-accent" : "border border-th-text-faint"
                }`}
              />
            )}
            <span className="truncate">{collapsed ? label[0] : label}</span>
          </button>
        );
      })}
    </div>
  );
}
