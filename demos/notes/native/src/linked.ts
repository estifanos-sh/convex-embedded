import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/native";
import { Session, type SessionState } from "@estifanos-sh/convex-embedded/peer";

import { Signal } from "../../lib/signal";

/**
 * This device's peer session with the account's other devices, open for the app's life: a session
 * with no reachable member dials nothing and costs nothing (docs/spec/sync/peers.yaml, Dialed), so
 * there is no switch. `state` is closed until the store has opened it.
 */
export class Linked {
  readonly state = new Signal<SessionState>({ kind: "closed" });
  #session: Session | undefined;
  #stop: (() => void) | undefined;

  static open(client: ConvexEmbeddedClient): Linked {
    const linked = new Linked();
    void Session.open(client).then(
      (session) => {
        linked.#session = session;
        linked.state.write(session.state());
        linked.#stop = session.subscribeToState((next) => linked.state.write(next));
      },
      () => undefined,
    );
    return linked;
  }

  async close(): Promise<void> {
    this.#stop?.();
    await this.#session?.close();
  }
}
