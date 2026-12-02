import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";
import { Session, type SessionState } from "@estifanos-sh/convex-embedded/peer";

const CLOSED: SessionState = { kind: "closed" };

/**
 * This browser's session with its user's other devices, opened once at the composition root and
 * never toggled: a session with no member in reach dials nothing (docs/spec/sync/peers.yaml,
 * Dialed). The status pill reads its links.
 */
export class Peers {
  #state: SessionState = CLOSED;
  #session: Session | undefined;
  #stop: (() => void) | undefined;
  readonly #listeners = new Set<() => void>();

  constructor(private readonly client: ConvexEmbeddedClient) {}

  get state(): SessionState {
    return this.#state;
  }

  async open(): Promise<void> {
    const session = await Session.open(this.client);
    this.#session = session;
    this.#stop = session.subscribeToState((state) => this.#write(state));
    this.#write(session.state());
  }

  async close(): Promise<void> {
    this.#stop?.();
    this.#stop = undefined;
    await this.#session?.close();
    this.#session = undefined;
    this.#write(CLOSED);
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  #write(state: SessionState): void {
    this.#state = state;
    for (const listener of this.#listeners) listener();
  }
}
