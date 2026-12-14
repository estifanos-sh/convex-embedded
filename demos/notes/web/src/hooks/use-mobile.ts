import { useSyncExternalStore } from "react";

import { viewport } from "../lib/client";

/** Whether the window is compact, read from the app's one `Viewport`. */
export function useIsMobile(): boolean {
  return useSyncExternalStore(viewport.subscribe, () => viewport.compact);
}
