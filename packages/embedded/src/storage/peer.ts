import { EmbeddedInvariantError, storageError } from "../lib/error";
import { record } from "../lib/record";
import type { CoreInput, PeersHead, PeersPart, PeersReport } from "./call";
import type { Admitted, Members, Observed } from "../../../../docs/spec/sync/peers.yaml";
import type { Linked } from "../../../../docs/spec/runtime/port.yaml";
import type { Unwind } from "../../../../docs/spec/storage/end.md";
import type { Relayed } from "../../../../docs/spec/runtime/browser.yaml";
import type { Signal as Observable } from "../../../../docs/engineering/shape.yaml";

/** {@link Linked} */
export interface NativeEndpoint {
  dial(key: Uint8Array, addresses: Uint8Array, relay: boolean): void;
  send(link: number, channel: number, bytes: Uint8Array): void;
  /** {@link Linked} */
  channel(link: number): void;
  closeLink(link: number): void;
  refuse(link: number, reason: string): void;
  browse(add: Uint8Array, drop: Uint8Array): void;
  /** {@link Linked} */
  counts?(): EndpointCounts;
  /** {@link Relayed} */
  visible?(): void;
  close(): void;
}

/** {@link Linked} */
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

/** {@link Linked} {@link Observed} */
export interface PeersFrame {
  /** {@link Observable} */
  readonly number: number;
  readonly report: PeersReport;
  readonly counts?: EndpointCounts;
}

/** {@link Linked} {@link Observed} */
export interface Peers extends PeersHead {
  readonly counts?: EndpointCounts;
  readonly parts: readonly PeersPart[];
}

/** {@link Linked} */
export interface NativeEndpoints {
  open(
    store: unknown,
    contract: string,
    schema: string,
    relay: string | undefined,
    reports: (heard: unknown) => void,
  ): NativeEndpoint;
}

type PeerState = { kind: "closed" } | { kind: "open"; endpoint: NativeEndpoint };

interface Inputs {
  give(input: CoreInput): void;
  /** {@link Unwind} */
  fail(error: Error): void;
}

const bytes = (field: unknown): Uint8Array | undefined =>
  field instanceof Uint8Array ? field : undefined;

const count = (field: unknown): number | undefined =>
  typeof field === "number" ? field : undefined;

/** {@link Linked} {@link Members} */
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

/** {@link Linked} {@link Admitted} */
export class Peer {
  private state: PeerState = { kind: "closed" };

  constructor(
    private readonly store: unknown,
    private readonly endpoints: NativeEndpoints | undefined,
    private readonly inputs: Inputs,
  ) {}

  listen(contract: string, schema: string, relay: string | undefined): void {
    if (this.state.kind === "open") return;
    if (this.endpoints === undefined) {
      this.inputs.give({
        kind: "endpoint",
        open: false,
        failure: { kind: "refused", message: "this host opens no peer endpoint" },
      });
      return;
    }
    try {
      const endpoint = this.endpoints.open(this.store, contract, schema, relay, (heard) => {
        if (this.state.kind !== "open") return;
        // {@link Unwind}
        if (record(heard)?.kind === "panicked") {
          this.state = { kind: "closed" };
          this.inputs.fail(new EmbeddedInvariantError("the peer endpoint's thread panicked"));
          return;
        }
        const input = decodeHeard(heard);
        if (input !== undefined) this.inputs.give(input);
      });
      this.state = { kind: "open", endpoint };
      this.inputs.give({ kind: "endpoint", open: true, ...(relay === undefined ? {} : { relay }) });
    } catch (error) {
      this.inputs.give({
        kind: "endpoint",
        open: false,
        failure: { kind: "network", message: storageError(error).message },
      });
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

  /** {@link Linked} */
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

  /** {@link Relayed} */
  visible(): void {
    if (this.state.kind === "open") this.state.endpoint.visible?.();
  }

  /** {@link Linked} */
  counts(): EndpointCounts | undefined {
    return this.state.kind === "open" ? this.state.endpoint.counts?.() : undefined;
  }

  close(): void {
    if (this.state.kind !== "open") return;
    this.state.endpoint.close();
    this.state = { kind: "closed" };
  }
}
