import type { EmbeddedClient } from "../client/client";
import { handle } from "../client/handle";
import type { Shared } from "../storage/peer";
import { Signal } from "../lib/signal";
import type { Closed, Gated, Members } from "../../../../docs/spec/sync/peers.yaml";

/** Why the latest link of a session was refused: an `EMBEDDED_PEER_REFUSED` reason ({@link Gated}). */
export type PeerRefusal = "contract" | "schema" | "identity" | "limit";

/**
 * Where a {@link Session} stands: open, with the member links whose handshake completed and the
 * reason the latest link was refused until a link opens, `null` for none; or closed.
 */
export type SessionState =
  | { readonly kind: "open"; readonly links: number; readonly refused: PeerRefusal | null }
  | { readonly kind: "closed" };

type Handle = { readonly kind: "open"; readonly stop: () => void } | { readonly kind: "closed" };

const CLOSED: SessionState = Object.freeze({ kind: "closed" });

/** The state of an open session the store's `shared` report names. */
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

/**
 * A session this device shares with its principal's other signed-in devices, the members the
 * deployment's directory names ({@link Members}): while any session of the store is open, each
 * write of this device reaches the members it links to as it lands, and theirs reach it, before
 * the deployment answers; every link is found and dialed by the device itself, and nothing a
 * member does changes what the deployment decides.
 */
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

  /**
   * Opens a session of `client`'s store, resolved once its core holds the handle; it never waits
   * on a peer, the network or sign-in. From then on, once the deployment's directory lists this
   * device under the signed-in principal, each write it makes is shared. A client already closed
   * rejects `EMBEDDED_CLOSED`.
   */
  static async open(client: EmbeddedClient): Promise<Session> {
    await client[handle].session.share(true);
    return new Session(client, client[handle].session.get());
  }

  state(): SessionState {
    return this.current.get();
  }

  /** Hears every move of {@link Session.state}; answers the function that stops it. */
  subscribeToState(cb: (state: SessionState) => void): () => void {
    return this.current.subscribe(cb);
  }

  /**
   * Closes this handle of the session, resolved once its core let it go; the
   * last one's close drops every write of another member the deployment has not answered
   * ({@link Closed}). A second close resolves at once.
   */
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
