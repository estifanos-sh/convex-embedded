import { canonicalJson } from "../lib/hash";
import type { RemoteScope, RemoteSubscription } from "../storage/types";

interface Held<T> {
  holders: Set<T>;
  subscription: RemoteSubscription;
}

/**
 * The hosted subscriptions the remote-scoped watchers form, each with the watchers holding it,
 * and what the remote actor was last told of them. The actor keys a subscription by its function,
 * arguments and cursor, so a pull key gathers every subscription the actor holds as one: a write
 * holds or releases exactly the pull keys that moved since the last, and a write costs what moved,
 * never the scope held.
 */
export class Scope<T> {
  private readonly held = new Map<string, Held<T>>();
  private readonly results = new Map<string, Set<T>>();
  /** The held subscriptions under each pull key, by their canonical form. */
  private readonly pulls = new Map<string, Set<string>>();
  /** The subscription the actor holds under each pull key, with its canonical form. */
  private readonly sent = new Map<
    string,
    { canonical: string; subscription: RemoteSubscription }
  >();
  /** The pull keys whose holding moved since the actor was last told. */
  private readonly dirty = new Set<string>();

  /** Whether the scope differs from what the actor was last told. */
  get moved(): boolean {
    return this.dirty.size > 0;
  }

  hold(holder: T, canonical: string, subscription: RemoteSubscription): void {
    let held = this.held.get(canonical);
    if (!held) {
      held = { holders: new Set(), subscription };
      this.held.set(canonical, held);
      const pull = Scope.pull(subscription);
      let canonicals = this.pulls.get(pull);
      if (!canonicals) {
        canonicals = new Set();
        this.pulls.set(pull, canonicals);
      }
      canonicals.add(canonical);
      this.dirty.add(pull);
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
      const pull = Scope.pull(subscription);
      const canonicals = this.pulls.get(pull);
      canonicals?.delete(canonical);
      if (canonicals?.size === 0) this.pulls.delete(pull);
      this.dirty.add(pull);
    }
    const results = this.results.get(subscription.resultCacheKey);
    results?.delete(holder);
    if (results?.size === 0) this.results.delete(subscription.resultCacheKey);
  }

  /** The holders whose subscription answers into the hosted result `key`. */
  holders(key: string): ReadonlySet<T> {
    return this.results.get(key) ?? new Set();
  }

  /**
   * What the actor must hear to hold the scope: the pull keys that moved since it was last told,
   * or with `whole`, for an actor that may hold anything, every pull key held or once sent. Under
   * a pull key it holds the least canonical subscription held, and releases what it was sent.
   */
  write(whole: boolean): RemoteScope {
    if (whole) {
      for (const pull of this.pulls.keys()) this.dirty.add(pull);
      for (const pull of this.sent.keys()) this.dirty.add(pull);
    }
    const hold: RemoteSubscription[] = [];
    const release: RemoteSubscription[] = [];
    for (const pull of this.dirty) {
      let least: string | undefined;
      for (const canonical of this.pulls.get(pull) ?? [])
        if (least === undefined || canonical < least) least = canonical;
      const sent = this.sent.get(pull);
      const held = least === undefined ? undefined : this.held.get(least);
      if (least !== undefined && held !== undefined) {
        if (!whole && sent?.canonical === least) continue;
        hold.push(held.subscription);
        this.sent.set(pull, { canonical: least, subscription: held.subscription });
      } else if (sent !== undefined) {
        release.push(sent.subscription);
        this.sent.delete(pull);
      }
    }
    this.dirty.clear();
    return { hold, release };
  }

  /** The actor's identity of a subscription: its function, arguments and cursor. */
  private static pull(subscription: RemoteSubscription): string {
    const { cursor } = subscription;
    return canonicalJson([
      subscription.fn,
      subscription.args,
      cursor === undefined ? null : [cursor.path, cursor.boundary],
    ]);
  }
}
