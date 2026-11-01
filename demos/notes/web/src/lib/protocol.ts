import { useSyncExternalStore } from "react";

import { client } from "./client";

export function useProtocol(): "current" | "mismatched" {
  return useSyncExternalStore(
    (notify) => client.subscribeToProtocol(notify),
    () => client.protocol(),
  );
}
