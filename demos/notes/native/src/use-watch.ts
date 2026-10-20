import type { Watch } from "convex/react";
import { useCallback, useSyncExternalStore } from "react";

export function useWatch<T>(watch: Watch<T>): T | undefined {
  const subscribe = useCallback((notify: () => void) => watch.onUpdate(notify), [watch]);
  const read = useCallback(() => watch.localQueryResult(), [watch]);
  return useSyncExternalStore(subscribe, read, read);
}
