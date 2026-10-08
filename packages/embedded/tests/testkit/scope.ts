import { canonicalJson } from "../../src/lib/hash";
import type { RemoteScope, RemoteSubscription } from "../../src/storage/types";

/** The subscriptions a remote actor holds, as the scope writes it heard leave them. */
export interface HeldScope {
  readonly subscriptions: RemoteSubscription[];
}

/**
 * A remote actor's scope, as a test reads it: each write's releases and holds folded in under
 * the actor's key for a subscription (its function, arguments and cursor), in the order held.
 */
export class Folded {
  private readonly held = new Map<string, RemoteSubscription>();

  take(scope: RemoteScope): HeldScope {
    for (const subscription of scope.release) this.held.delete(Folded.key(subscription));
    for (const subscription of scope.hold) this.held.set(Folded.key(subscription), subscription);
    return { subscriptions: [...this.held.values()] };
  }

  private static key(subscription: RemoteSubscription): string {
    const { cursor } = subscription;
    return canonicalJson([
      subscription.fn,
      subscription.args,
      cursor === undefined ? null : [cursor.path, cursor.boundary],
    ]);
  }
}
