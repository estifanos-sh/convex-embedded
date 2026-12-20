import { EmbeddedClosedError, EmbeddedInvariantError } from "../lib/error";
import { Writer } from "../lib/writer";
import { writeInput, type CoreInput } from "../storage/call";
import type { Host } from "../storage/host";
import type { CoreTransport } from "../storage/native";
import { Peer } from "../storage/peer";
import { Performer } from "../storage/performer";
import type { Hosted } from "../../../../docs/spec/runtime/addon.yaml";
import type { Wiped } from "../../../../docs/spec/runtime/port.yaml";

/** {@link Hosted} */
export interface NativeHosts {
  open(
    path: string,
    selectorKey: string,
    identityKey: string,
    key: Uint8Array,
    effects: (reply: Uint8Array) => void,
  ): Promise<NativeHosted>;
  delete(path: string): Promise<void>;
}

/** {@link Hosted} */
export interface NativeHosted {
  call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array>;
  give(inputs: Uint8Array): number;
  close(): Promise<void>;
}

/** {@link Hosted} */
type CoreState =
  | { kind: "asked"; given: Uint8Array[] }
  | { kind: "open"; hosted: NativeHosted }
  | { kind: "fenced"; hosted: NativeHosted; done: Promise<void> }
  | { kind: "closed" };

/** {@link Hosted} */
export class HostCore implements CoreTransport {
  readonly client: Performer;
  private state: CoreState = { kind: "asked", given: [] };

  private constructor(host: Host) {
    this.client = new Performer(this, host, new Peer(undefined, undefined, this));
  }

  static async open(
    hosts: NativeHosts,
    host: Host,
    path: string,
    selectorKey: string,
    identityKey: string,
    key: Uint8Array,
  ): Promise<HostCore> {
    const core = new HostCore(host);
    const hosted = await hosts.open(path, selectorKey, identityKey, key, (reply) => {
      core.client.receive(reply);
    });
    const { state } = core;
    core.state = { kind: "open", hosted };
    if (state.kind === "asked") for (const given of state.given) core.hand(hosted, given);
    return core;
  }

  async call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array> {
    if (this.client.state.kind === "closed") throw this.client.state.error;
    const { state } = this;
    if (state.kind === "asked") throw new EmbeddedInvariantError("the store is not open yet");
    if (state.kind === "closed") throw new EmbeddedClosedError("the store was closed");
    return await state.hosted.call(request, tail);
  }

  /** {@link Wiped} */
  give(input: CoreInput): void {
    const { state } = this;
    if (state.kind === "closed" || this.client.state.kind === "closed") {
      if (input.kind === "slotted") input.secret?.fill(0);
      return;
    }
    const out = new Writer();
    writeInput(out, input);
    const given = out.finish();
    if (input.kind === "slotted") input.secret?.fill(0);
    if (state.kind === "asked") state.given.push(given);
    else this.hand(state.hosted, given);
  }

  /** {@link Wiped} */
  private hand(hosted: NativeHosted, given: Uint8Array): void {
    try {
      hosted.give(given);
    } catch (error) {
      this.client.fail(error);
    } finally {
      given.fill(0);
    }
  }

  fail(error: Error): void {
    this.client.fail(error);
  }

  close(): Promise<void> {
    const { state } = this;
    if (state.kind === "fenced") return state.done;
    if (state.kind === "closed" || state.kind === "asked") return Promise.resolve();
    const done = Promise.withResolvers<void>();
    this.state = { kind: "fenced", hosted: state.hosted, done: done.promise };
    this.shutdown(state.hosted)
      .then(() => {
        this.state = { kind: "closed" };
      })
      .then(done.resolve, done.reject);
    return done.promise;
  }

  private async shutdown(hosted: NativeHosted): Promise<void> {
    try {
      await hosted.close();
    } finally {
      this.client.close(new EmbeddedClosedError("the store was closed"));
    }
  }
}
