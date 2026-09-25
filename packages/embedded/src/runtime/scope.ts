import type { RemoteScope, RemoteSubscription } from "../storage/types";

interface Held<T> {
  holders: Set<T>;
  subscription: RemoteSubscription;
}

/**
 * The hosted subscriptions the remote-scoped watchers form, each with the watchers holding it.
 * The scope moves only when a subscription gains its first holder or loses its last, so a
 * publish that finds it unmoved writes nothing and visits no watcher.
 */
export class Scope<T> {
  /** Whether the scope differs from the last one listed. */
  moved = true;
  private readonly held = new Map<string, Held<T>>();
  private readonly results = new Map<string, Set<T>>();

  hold(holder: T, canonical: string, subscription: RemoteSubscription): void {
    let held = this.held.get(canonical);
    if (!held) {
      held = { holders: new Set(), subscription };
      this.held.set(canonical, held);
      this.moved = true;
    }
    held.holders.add(holder);
    let results = this.results.get(subscription.resultCacheKey);
    if (!results) {
      results = new Set();
      this.results.set(subscription.resultCacheKey, results);
    }
    results.add(holder);
  }

  release(holder: T, canonical: string, subscription: RemoteSubscription): void {
    const held = this.held.get(canonical);
    held?.holders.delete(holder);
    if (held?.holders.size === 0) {
      this.held.delete(canonical);
      this.moved = true;
    }
    const results = this.results.get(subscription.resultCacheKey);
    results?.delete(holder);
    if (results?.size === 0) this.results.delete(subscription.resultCacheKey);
  }

  /** The holders whose subscription answers into the hosted result `key`. */
  holders(key: string): ReadonlySet<T> {
    return this.results.get(key) ?? new Set();
  }

  /** The scope in canonical order; it is unmoved until the next first hold or last release. */
  list(): RemoteScope {
    this.moved = false;
    const sorted = [...this.held].sort(([left], [right]) =>
      left < right ? -1 : left > right ? 1 : 0,
    );
    return { subscriptions: sorted.map(([, held]) => held.subscription) };
  }
}
