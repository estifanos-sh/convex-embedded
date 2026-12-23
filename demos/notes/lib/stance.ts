import type {
  EmbeddedConnectionError,
  PausedState,
  PeersState,
  ProtocolState,
} from "@estifanos-sh/convex-embedded/browser";
import type { ConnectionState } from "convex/browser";

import { Signal } from "./signal.ts";

/** What a host's client reports about its link: the browser's and React Native's alike. */
export interface Reports {
  connectionState(): ConnectionState;
  subscribeToConnectionState(cb: (state: ConnectionState) => void): () => void;
  protocol(): ProtocolState;
  subscribeToProtocol(cb: (protocol: ProtocolState) => void): () => void;
  failure(): EmbeddedConnectionError | null;
  subscribeToFailure(cb: (failure: EmbeddedConnectionError | null) => void): () => void;
  paused(): PausedState;
  subscribeToPaused(cb: (paused: PausedState) => void): () => void;
  peers(): PeersState | undefined;
  subscribeToPeers(cb: (peers: PeersState | undefined) => void): () => void;
}

/**
 * Where this device's writes stand, each variant holding only what it says: `links` the account's
 * devices this one is linked to directly; `unsent` the writes the deployment has not answered,
 * where they can still go or wait; `code` the typed code sync stopped by (`client.failure()`).
 * `unsigned` is the wait to sign in (`client.paused()`), ahead of the link's own state
 * once the deployment is in reach: offline, a token cannot refresh, so the missing link is the cause.
 * `elsewhere` is this tab's turn to wait while another account's tab holds the browser's one
 * session (`paused` `account`); its edits wait here and send once that tab closes or hides.
 */
export type Stance =
  | {
      readonly kind: "synced" | "dialed" | "outdated" | "unsigned" | "elsewhere";
      readonly links: number;
    }
  | { readonly kind: "unsettled" | "offline"; readonly unsent: number; readonly links: number }
  | {
      readonly kind: "stopped";
      readonly unsent: number;
      readonly links: number;
      readonly code: string;
    };

/** Out of reach of the deployment after reaching it once, whatever else the stance says. */
function away(connection: ConnectionState): boolean {
  return (
    !connection.isWebSocketConnected &&
    (connection.hasEverConnected || connection.connectionRetries > 0)
  );
}

/**
 * The device's stance, built once at an app's composition root over its client, and written only when what it says changes: a keystroke moves the unsent count, and
 * the stance only while it says that count. `away` is the link alone, for lines that show only
 * offline; `peers` the rooms this device is linked into.
 */
export class Status {
  readonly state: Signal<Stance>;
  readonly away: Signal<boolean>;
  readonly peers: Signal<PeersState | undefined>;
  readonly #stops: readonly (() => void)[];

  constructor(private readonly client: Reports) {
    this.state = new Signal(this.#stance());
    this.away = new Signal(away(client.connectionState()));
    this.peers = new Signal(client.peers());
    const read = (): void => {
      const next = this.#stance();
      if (!Status.#same(this.state.get(), next)) this.state.write(next);
      this.away.write(away(this.client.connectionState()));
      this.peers.write(this.client.peers());
    };
    this.#stops = [
      client.subscribeToConnectionState(read),
      client.subscribeToProtocol(read),
      client.subscribeToFailure(read),
      client.subscribeToPaused(read),
      client.subscribeToPeers(read),
    ];
  }

  close(): void {
    for (const stop of this.#stops) stop();
  }

  #stance(): Stance {
    const connection = this.client.connectionState();
    const links = this.client.peers()?.links ?? 0;
    const unsent = connection.inflightMutations;
    if (this.client.protocol() !== "current") return { kind: "outdated", links };
    const failure = this.client.failure();
    if (failure !== null) return { kind: "stopped", unsent, links, code: failure.code };
    if (away(connection)) return { kind: "offline", unsent, links };
    const paused = this.client.paused();
    if (paused === "account") return { kind: "elsewhere", links };
    if (paused !== null) return { kind: "unsigned", links };
    if (connection.isWebSocketConnected)
      return unsent === 0 ? { kind: "synced", links } : { kind: "unsettled", unsent, links };
    return { kind: "dialed", links };
  }

  static #same(left: Stance, right: Stance): boolean {
    if (left.kind !== right.kind || left.links !== right.links) return false;
    if (left.kind === "stopped" && right.kind === "stopped")
      return left.unsent === right.unsent && left.code === right.code;
    if ("unsent" in left && "unsent" in right) return left.unsent === right.unsent;
    return true;
  }
}

/** The host a stance is said on: a browser reloads to catch up, an app updates. */
export type Host = "browser" | "device";

/** Where sync stands in a word or two, the state alone and never a count: "Up to date". */
export function stanceWord(kind: Stance["kind"], host: Host): string {
  switch (kind) {
    case "synced":
      return "Up to date";
    case "unsettled":
      return "Sending";
    case "unsigned":
      return "Waiting to sign in";
    case "elsewhere":
      return "Another account is active";
    case "dialed":
      return "Connecting";
    case "offline":
      return "Offline";
    case "stopped":
      return "Stopped";
    case "outdated":
      return host === "browser" ? "Needs a reload" : "Needs an update";
  }
}

/** How many edits wait here, as a phrase: "3 edits", "1 edit". */
export function edits(count: number): string {
  return count === 1 ? "1 edit" : `${count} edits`;
}

/** Where this host's unsent edits are: "Your edits are saved on this browser.", "1 edit is waiting to send." */
export function waiting(unsent: number, host: Host): string {
  return unsent === 0
    ? `Your edits are saved on this ${host}.`
    : `${edits(unsent)} ${unsent === 1 ? "is" : "are"} waiting to send.`;
}

/** The devices this one is linked to directly, in a sentence, or `null` for none. */
export function linkedTo(links: number): string | null {
  if (links === 0) return null;
  return `Linked to ${links === 1 ? "1 of your devices" : `${links} of your devices`} directly.`;
}
