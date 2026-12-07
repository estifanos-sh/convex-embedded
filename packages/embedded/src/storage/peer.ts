import { errorMessage } from "../lib/error";
import { record } from "../lib/record";
import type { CoreInput, PeersReport } from "./call";
import type { Host } from "./host";
import type { Admitted, Members, Observed } from "../../../../docs/spec/sync/peers.yaml";

/** The addon's endpoint, open under the device key of the store it was opened over. */
export interface NativeEndpoint {
  dial(key: Uint8Array, addresses: Uint8Array, relay: boolean): void;
  send(link: number, channel: number, bytes: Uint8Array): void;
  /** Opens a room's stream on `link`, reported `channeled`. */
  channel(link: number): void;
  closeLink(link: number): void;
  refuse(link: number, reason: string): void;
  browse(add: Uint8Array, drop: Uint8Array): void;
  /** What the endpoint counted, where its host reads it on the thread that runs it. */
  counts?(): EndpointCounts;
  close(): void;
}

/** What an endpoint counted (`endpoint::Counts`): links, datagrams and bytes, and paths. */
export interface EndpointCounts {
  readonly opened: number;
  readonly ended: number;
  readonly datagramsIn: number;
  readonly datagramsOut: number;
  readonly bytesIn: number;
  readonly bytesOut: number;
  readonly relayIn: number;
  readonly relayOut: number;
  readonly direct: number;
  readonly rounds: number;
  readonly reflexive: number;
}

/**
 * The `peers` report as its host shows it ({@link Observed}): the core's, with its endpoint's
 * counts as they stood when the report moved, where the host reads them.
 */
export interface Peers extends PeersReport {
  readonly counts?: EndpointCounts;
}

/** The artifact's `Endpoint`: what opens an endpoint over one of its stores. */
export interface NativeEndpoints {
  open(
    store: unknown,
    contract: string,
    schema: string,
    relay: string | undefined,
    reports: (heard: unknown) => void,
  ): NativeEndpoint;
}

/**
 * Where the store's session stands, as the core last told its host: open with the member links
 * whose handshake completed and the reason the latest link was refused, or closed.
 */
export interface Shared {
  readonly open: boolean;
  readonly links: number;
  readonly refused?: string;
}

type PeerState = { kind: "closed" } | { kind: "open"; endpoint: NativeEndpoint };

interface Inputs {
  give(input: CoreInput): void;
}

const bytes = (field: unknown): Uint8Array | undefined =>
  field instanceof Uint8Array ? field : undefined;

const count = (field: unknown): number | undefined =>
  typeof field === "number" ? field : undefined;

/**
 * The input one report of the endpoint's thread is for the core, or none: what DNS-SD found and
 * what each link did ({@link Members}).
 */
function decodeHeard(value: unknown): CoreInput | undefined {
  const heard = record(value);
  const key = bytes(heard?.key);
  const link = count(heard?.link);
  const channel = count(heard?.channel);
  switch (heard?.kind) {
    case "browsed":
      return { kind: "browsed" };
    case "found": {
      const addresses = bytes(heard.addresses);
      return key === undefined || addresses === undefined
        ? undefined
        : { kind: "found", key, addresses };
    }
    case "dialed":
      return key === undefined
        ? undefined
        : { kind: "dialed", key, ...(link === undefined ? {} : { link }) };
    case "opened":
      return key === undefined || link === undefined || typeof heard.dialed !== "boolean"
        ? undefined
        : { kind: "linked", link, key, dialed: heard.dialed };
    case "received": {
      const received = bytes(heard.bytes);
      return link === undefined || channel === undefined || received === undefined
        ? undefined
        : { kind: "received", link, channel, bytes: received };
    }
    case "writable":
      return link === undefined || channel === undefined
        ? undefined
        : { kind: "writable", link, channel };
    case "channeled":
      return link === undefined || typeof heard.opened !== "boolean"
        ? undefined
        : {
            kind: "channeled",
            link,
            opened: heard.opened,
            ...(channel === undefined ? {} : { channel }),
          };
    case "ended":
      return link === undefined || typeof heard.ended !== "string"
        ? undefined
        : { kind: "unlinked", link, ended: heard.ended };
    case "relayed":
      return { kind: "relay" };
    case "down":
      return typeof heard.down === "string" ? { kind: "relay", down: heard.down } : undefined;
    default:
      return undefined;
  }
}

/**
 * The host's endpoint as the core's session asks for it: opened on `listen` under the device key
 * the store's slot holds, closed on `unlisten`, and each of its reports handed back to the core as
 * an input, at the relay the core names ({@link Admitted}), none before the directory lists its key. A host whose
 * loop performs the endpoint itself (React Native's module) is handed none.
 */
export class Peer {
  private state: PeerState = { kind: "closed" };

  constructor(
    private readonly store: unknown,
    private readonly endpoints: NativeEndpoints | undefined,
    private readonly inputs: Inputs,
    private readonly host: Host,
  ) {}

  listen(contract: string, schema: string, relay: string | undefined): void {
    if (this.state.kind === "open" || this.endpoints === undefined) return;
    try {
      const endpoint = this.endpoints.open(this.store, contract, schema, relay, (heard) => {
        const input = decodeHeard(heard);
        if (input !== undefined && this.state.kind === "open") this.inputs.give(input);
      });
      this.state = { kind: "open", endpoint };
      this.inputs.give({ kind: "endpoint", open: true, ...(relay === undefined ? {} : { relay }) });
    } catch (error) {
      this.host.fault("peer.listen", errorMessage(error));
    }
  }

  unlisten(): void {
    if (this.state.kind !== "open") return;
    const { endpoint } = this.state;
    this.state = { kind: "closed" };
    endpoint.close();
    this.inputs.give({ kind: "endpoint", open: false });
  }

  dial(key: Uint8Array, addresses: Uint8Array, relay: boolean): void {
    if (this.state.kind === "open") this.state.endpoint.dial(key, addresses, relay);
    else this.inputs.give({ kind: "dialed", key });
  }

  transmit(link: number, channel: number, bytes: Uint8Array): void {
    if (this.state.kind === "open") this.state.endpoint.send(link, channel, bytes);
  }

  /** Opens a room's stream on `link`; a closed endpoint opens none. */
  channel(link: number): void {
    if (this.state.kind === "open") this.state.endpoint.channel(link);
    else this.inputs.give({ kind: "channeled", link, opened: true });
  }

  unlink(link: number, refusal: string | undefined): void {
    if (this.state.kind !== "open") return;
    if (refusal === undefined) this.state.endpoint.closeLink(link);
    else this.state.endpoint.refuse(link, refusal);
  }

  browse(add: Uint8Array, drop: Uint8Array): void {
    if (this.state.kind === "open") this.state.endpoint.browse(add, drop);
  }

  /** What the open endpoint counted, where the artifact reads it; none while it is closed. */
  counts(): EndpointCounts | undefined {
    return this.state.kind === "open" ? this.state.endpoint.counts?.() : undefined;
  }

  close(): void {
    if (this.state.kind !== "open") return;
    this.state.endpoint.close();
    this.state = { kind: "closed" };
  }
}
