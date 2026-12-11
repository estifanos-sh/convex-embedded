import type { EmbeddedClient } from "../client/client";
import { handle } from "../client/handle";
import type { Shared } from "../storage/peer";
import { Signal } from "../lib/signal";
import type { Gated, Scope, Handle, Stance } from "../../../../docs/spec/sync/peers.yaml";

/** {@link Stance}, {@link Gated} */
export type PeerRefusal = "contract" | "schema" | "identity" | "limit";

/** {@link Stance} */
export type SessionState =
  | { readonly kind: "open"; readonly links: number; readonly refused: PeerRefusal | null }
  | { readonly kind: "closed" };

type Handle = { readonly kind: "open"; readonly stop: () => void } | { readonly kind: "closed" };

const CLOSED: SessionState = Object.freeze({ kind: "closed" });

/** {@link Stance} */
function opened({ links, refused }: Shared): SessionState {
  return Object.freeze({ kind: "open", links, refused: decodeRefusal(refused) });
}

function decodeRefusal(reason: string | undefined): PeerRefusal | null {
  switch (reason) {
    case "contract":
    case "schema":
    case "identity":
    case "limit":
      return reason;
    default:
      return null;
  }
}

/** {@link Handle}, {@link Scope} */
export class Session {
  private readonly current: Signal<SessionState>;
  private handle: Handle;

  private constructor(
    private readonly client: EmbeddedClient,
    shared: Shared,
  ) {
    this.current = new Signal(opened(shared));
    const stop = client[handle].session.subscribe((next) => {
      if (this.handle.kind === "open") this.current.write(opened(next));
    });
    this.handle = { kind: "open", stop };
  }

  /** {@link Handle} */
  static async open(client: EmbeddedClient): Promise<Session> {
    await client[handle].session.share(true);
    return new Session(client, client[handle].session.get());
  }

  state(): SessionState {
    return this.current.get();
  }

  /** {@link Stance} */
  subscribeToState(cb: (state: SessionState) => void): () => void {
    return this.current.subscribe(cb);
  }

  /** {@link Handle} */
  async close(): Promise<void> {
    if (this.handle.kind === "closed") return;
    this.handle.stop();
    this.handle = { kind: "closed" };
    this.current.write(CLOSED);
    await this.client[handle].session.share(false);
  }

  async [Symbol.asyncDispose](): Promise<void> {
    await this.close();
  }
}
