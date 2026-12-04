import type { EmbeddedConnectionError } from "@estifanos-sh/convex-embedded/browser";
import { useSyncExternalStore } from "react";

import { client } from "./client";

export function useFailure(): EmbeddedConnectionError | null {
  return useSyncExternalStore(
    (notify) => client.subscribeToFailure(notify),
    () => client.failure(),
  );
}
