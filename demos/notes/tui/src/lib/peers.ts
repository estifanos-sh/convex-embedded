import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/bun";
import { Session, type SessionState } from "@estifanos-sh/convex-embedded/peer";

import { Signal } from "../../../lib/signal.ts";

/**
 * This machine's session with its user's other devices and the space members in reach, on the
 * local network or through the deployment's relays (docs/spec/sync/peers.yaml): opened once the
 * person is signed in, and never toggled, as the web app holds it. `asked` ends when the session
 * answers, `fenced` when its close does.
 */
type Held =
  | { readonly kind: "closed" }
  | { readonly kind: "asked"; readonly done: Promise<void> }
  | { readonly kind: "open"; readonly session: Session; readonly stop: () => void }
  | { readonly kind: "fenced"; readonly done: Promise<void> };

const CLOSED: SessionState = { kind: "closed" };

export class Peers {
  readonly state = new Signal<SessionState>(CLOSED);
  #held: Held = { kind: "closed" };

  constructor(private readonly client: ConvexEmbeddedClient) {}

  open(): Promise<void> {
    const held = this.#held;
    if (held.kind === "asked") return held.done;
    if (held.kind === "open") return Promise.resolve();
    const done = Session.open(this.client).then((session) => {
      const stop = session.subscribeToState((state) => this.state.write(state));
      this.#held = { kind: "open", session, stop };
      this.state.write(session.state());
    });
    this.#held = { kind: "asked", done };
    return done;
  }

  async close(): Promise<void> {
    const held = this.#held;
    if (held.kind === "fenced") return held.done;
    if (held.kind === "asked") await held.done.catch(() => undefined);
    const now = this.#held;
    if (now.kind !== "open") return;
    now.stop();
    const done = now.session.close().then(() => {
      this.#held = { kind: "closed" };
      this.state.write(CLOSED);
    });
    this.#held = { kind: "fenced", done };
    return done;
  }
}
