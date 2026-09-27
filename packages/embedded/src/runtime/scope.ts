import type { RemoteScope, RemoteSubscription } from "../storage/types";
import { Ordered } from "./ordered";

interface Held<T> {
  holders: Set<T>;
  subscription: RemoteSubscription;
}

/**
 * The hosted subscriptions the remote-scoped watchers form, each with the watchers holding it.
 * The scope moves only when a subscription gains its first holder or loses its last, so a
 * publish that finds it unmoved writes nothing and visits no watcher. The subscriptions are kept
 * in canonical order as they move, so listing them walks them once and sorts nothing.
 */
export class Scope<T> {
  /** Whether the scope differs from the last one listed. */
  moved = true;
  private readonly held = new Map<string, Held<T>>();
  private readonly results = new Map<string, Set<T>>();
  private order = new Ordered<string>((left, right) => (left < right ? -1 : left > right ? 1 : 0));

  hold(holder: T, canonical: string, subscription: RemoteSubscription): void {
    let held = this.held.get(canonical);
    if (!held) {
      held = { holders: new Set(), subscription };
      this.held.set(canonical, held);
      this.order = this.order.insert(canonical);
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
      this.order = this.order.delete(canonical);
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
    const subscriptions: RemoteSubscription[] = [];
    for (const canonical of this.order.walk(() => true, false)) {
      const held = this.held.get(canonical);
      if (held !== undefined) subscriptions.push(held.subscription);
    }
    return { subscriptions };
  }
}
