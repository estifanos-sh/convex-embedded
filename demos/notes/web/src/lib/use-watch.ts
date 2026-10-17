import { useCallback, useRef, useSyncExternalStore } from "react";

export type QueryState<T> =
  | { query: "loading" }
  | { query: "ready"; value: T }
  | { query: "failed"; error: unknown };

export type QueryWatch<T> = {
  localQueryResult(): T | undefined;
  onUpdate(callback: () => void): () => void;
};

const loadingQuery: QueryState<never> = { query: "loading" };
const noSubscription = () => {};

export function useEmbeddedWatch<T>(watch: QueryWatch<T> | null): QueryState<T> {
  const snapshot = useRef<{ state: QueryState<T>; watch: QueryWatch<T> | null }>({
    state: loadingQuery,
    watch,
  });
  const getSnapshot = useCallback((): QueryState<T> => {
    if (snapshot.current.watch !== watch) {
      snapshot.current = { state: loadingQuery, watch };
    }
    if (watch === null) return snapshot.current.state;
    try {
      const value = watch.localQueryResult();
      if (value === undefined) return snapshot.current.state;
      if (
        snapshot.current.state.query === "ready" &&
        Object.is(snapshot.current.state.value, value)
      ) {
        return snapshot.current.state;
      }
      return (snapshot.current.state = { query: "ready", value });
    } catch (error) {
      if (
        snapshot.current.state.query === "failed" &&
        Object.is(snapshot.current.state.error, error)
      ) {
        return snapshot.current.state;
      }
      return (snapshot.current.state = { query: "failed", error });
    }
  }, [watch]);
  const subscribe = useCallback(
    (notify: () => void) => watch?.onUpdate(notify) ?? noSubscription,
    [watch],
  );
  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
}
