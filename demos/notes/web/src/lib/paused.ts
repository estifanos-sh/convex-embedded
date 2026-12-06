import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

/** What replication waits on to sign in, as its last `remote.tick` span said. */
export type PausedState = "token" | "identity" | null;

/**
 * Whether the session waits to sign in: a token it asked of the tab holding it, or the
 * deployment's answer of whom that token names (`queued.paused` on each `remote.tick` span). The
 * status line reads it.
 */
export class Paused {
  #state: PausedState = null;
  #stop: (() => void) | undefined;
  readonly #listeners = new Set<() => void>();

  constructor(private readonly client: ConvexEmbeddedClient) {}

  get state(): PausedState {
    return this.#state;
  }

  open(): void {
    this.#stop ??= this.client.trace.subscribe((span) => {
      if (span.name !== "remote.tick") return;
      const paused = span.attributes["queued.paused"];
      this.#write(paused === "token" || paused === "identity" ? paused : null);
    });
  }

  close(): void {
    this.#stop?.();
    this.#stop = undefined;
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  #write(state: PausedState): void {
    if (state === this.#state) return;
    this.#state = state;
    for (const listener of this.#listeners) listener();
  }
}
