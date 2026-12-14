import { Session, type SessionState } from "@estifanos-sh/convex-embedded/peer";

import { Signal } from "./signal.ts";

/**
 * A device's session with its user's other devices and the space members in reach, on the local
 * network or through the deployment's relays (docs/spec/sync/peers.yaml): opened once and never
 * toggled, since a session with no member in reach dials nothing (Dialed). `asked` ends when the
 * session answers, open or refused, `fenced` when its close does.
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

  constructor(private readonly client: Parameters<typeof Session.open>[0]) {}

  open(): Promise<void> {
    const held = this.#held;
    if (held.kind === "asked") return held.done;
    if (held.kind === "open") return Promise.resolve();
    const done = Session.open(this.client).then(
      (session) => {
        const stop = session.subscribeToState((state) => this.state.write(state));
        this.#held = { kind: "open", session, stop };
        this.state.write(session.state());
      },
      (error: unknown) => {
        this.#held = { kind: "closed" };
        throw error;
      },
    );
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
