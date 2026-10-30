import { useSyncExternalStore } from "react";

import type { Signal } from "../../../lib/signal";

/** The signal's value, the component rendering again only when it is written. */
export function useSignal<T>(signal: Signal<T>): T {
  return useSyncExternalStore(signal.subscribe, signal.get, signal.get);
}
