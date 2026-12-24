import { useCallback, useEffect } from "react";
import { useStore } from "jotai";
import { currentViewAtom } from "../atoms/navigation";
import {
  availableServicesAtom,
  currentServiceAtom,
  lastServiceAtom,
  lastViewsAtom,
} from "../atoms/service";
import { homeView } from "../lib/serviceViews";
import type { Provider } from "../types";
import { useNavigation } from "./useNavigation";

/** Shows another service, on the page it was left on; the service already
 *  shown goes back to its home. Playback is not concerned. */
export function useServiceSwitch() {
  const store = useStore();
  const { navigateTo } = useNavigation();
  return useCallback(
    (service: Provider) => {
      if (!store.get(availableServicesAtom).includes(service)) return;
      const stay = store.get(currentServiceAtom) === service;
      const last = stay ? undefined : store.get(lastViewsAtom)[service];
      navigateTo(last ?? homeView(service));
    },
    [store, navigateTo],
  );
}

/** Remembers the page of each service, however it was reached: link, search,
 *  back and forward. */
export function useServiceMemory() {
  const store = useStore();
  useEffect(() => {
    const remember = () => {
      const service = store.get(currentServiceAtom);
      const view = store.get(currentViewAtom);
      if (store.get(lastServiceAtom) !== service)
        store.set(lastServiceAtom, service);
      if (store.get(lastViewsAtom)[service] !== view)
        store.set(lastViewsAtom, (v) => ({ ...v, [service]: view }));
    };
    return store.sub(currentViewAtom, remember);
  }, [store]);
}
