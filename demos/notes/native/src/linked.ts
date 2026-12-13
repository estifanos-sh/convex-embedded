import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/native";
import { Session, type SessionState } from "@estifanos-sh/convex-embedded/peer";

import { Signal } from "../../lib/signal";

import { device } from "./device";

/**
 * This device's peer session with the account's other devices, open for the app's life: a session
 * with no reachable member dials nothing and costs nothing (docs/spec/sync/peers.yaml, Dialed), so
 * there is no switch. `state` is closed until the store has opened it; a session that never opens
 * leaves it closed, its failure on the device's log.
 */
export class Linked {
  readonly state = new Signal<SessionState>({ kind: "closed" });
  /** The session and its state subscription, set together once it opens. */
  #held: { readonly session: Session; readonly stop: () => void } | undefined;

  static open(client: ConvexEmbeddedClient): Linked {
    const linked = new Linked();
    void Session.open(client).then(
      (session) => {
        linked.#held = {
          session,
          stop: session.subscribeToState((next) => linked.state.write(next)),
        };
        linked.state.write(session.state());
      },
      (error: unknown) => device.log(`the peer session never opened: ${String(error)}`),
    );
    return linked;
  }

  async close(): Promise<void> {
    this.#held?.stop();
    await this.#held?.session.close();
  }
}
