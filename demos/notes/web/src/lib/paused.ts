import type { PausedState } from "@estifanos-sh/convex-embedded/browser";
import { useSyncExternalStore } from "react";

import { client } from "./client";

export function usePaused(): PausedState {
  return useSyncExternalStore(
    (notify) => client.subscribeToPaused(notify),
    () => client.paused(),
  );
}
