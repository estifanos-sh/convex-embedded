import { AppState, type NativeEventSubscription } from "react-native";

import { EmbeddedClosedError, EmbeddedInvariantError, storageError } from "../lib/error";
import { number, record, text } from "../lib/record";
import { Writer } from "../lib/writer";
import { writeInput, type CoreInput, type Transport } from "../storage/call";
import type { Host } from "../storage/host";
import { Peer } from "../storage/peer";
import { Performer } from "../storage/performer";
import type { Spec } from "../../../platforms/react-native/specs/NativeConvexEmbedded";
import type { Edges } from "../../../../docs/spec/storage/durability.md";
import type { Closed, Handle, Read, Urls, Viewed } from "../../../../docs/spec/runtime/hermes.yaml";
import type { Unwind } from "../../../../docs/spec/storage/end.md";

export type BlobAnswer = { blobId: string; size: number } | { refused: string } | null;

type HandleState =
  | { readonly kind: "open" }
  | { readonly kind: "fenced"; readonly done: Promise<void> }
  | { readonly kind: "closed" };

/** {@link Handle} {@link Edges} */
export class StoreHandle implements Transport {
  readonly client: Performer;
  private readonly background: NativeEventSubscription;
  private state: HandleState = { kind: "open" };

  private constructor(
    private readonly native: Spec,
    host: Host,
    private id = 0,
  ) {
    this.client = new Performer(this, host, new Peer(undefined, undefined, this));
    this.background = AppState.addEventListener("change", (state) => {
      if (state !== "background" && state !== "active") return;
      const visible = state === "active";
      for (const provider of host.providers)
        this.client.give({ kind: "visibility", provider, visible });
      if (!visible) this.client.ask({ kind: "flush" }).catch(() => undefined);
    });
  }

  static async open(
    native: Spec,
    host: Host,
    path: string,
    defaultIdentityKey: string,
    keychainAccessGroup: string | undefined,
  ): Promise<StoreHandle> {
    const handle = new StoreHandle(native, host);
    try {
      handle.id = await native.open(
        path,
        path,
        defaultIdentityKey,
        { effects: (reply: ArrayBuffer) => handle.client.receive(new Uint8Array(reply)) },
        keychainAccessGroup ?? null,
      );
    } catch (error) {
      handle.background.remove();
      throw error;
    }
    return handle;
  }

  async call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array> {
    if (this.client.state.kind === "closed") throw this.client.state.error;
    const reply = await this.native.call(this.id, Writer.join(request, tail));
    if (!(reply instanceof ArrayBuffer))
      throw new EmbeddedInvariantError("the module replied no bytes");
    return new Uint8Array(reply);
  }

  /** {@link Unwind} */
  fail(error: Error): void {
    this.client.fail(error);
  }

  give(input: CoreInput): void {
    if (this.client.state.kind === "closed") return;
    const out = new Writer();
    writeInput(out, input);
    try {
      this.native.give(this.id, out.finish());
    } catch (error) {
      this.client.fail(error);
    }
  }

  /** {@link Urls} */
  async exportFile(
    key: string,
    op: number,
    size: number,
    contentType: string | null,
  ): Promise<string | null> {
    try {
      return await this.native.exportFile(this.id, key, op, size, contentType);
    } catch (error) {
      throw storageError(error);
    }
  }

  /** {@link Urls} */
  releaseFile(url: string): void {
    this.native.releaseFile(this.id, url);
  }

  /** {@link Viewed} */
  async importBlob(
    blobId: string,
    offset: number,
    size: number,
    op: number,
    chunk: number,
  ): Promise<void> {
    try {
      await this.native.importBlob(this.id, blobId, offset, size, op, chunk);
    } catch (error) {
      throw storageError(error);
    }
  }

  /** {@link Read} */
  async exportBlob(key: string, op: number, size: number): Promise<BlobAnswer> {
    let raw: unknown;
    try {
      raw = await this.native.exportBlob(this.id, key, op, size);
    } catch (error) {
      throw storageError(error);
    }
    const answer = record(raw);
    if (answer === undefined) return null;
    const refused = text(answer.refused);
    if (refused !== undefined) return { refused };
    const blobId = text(answer.blobId);
    const length = number(answer.size);
    if (blobId === undefined || length === undefined)
      throw new EmbeddedInvariantError("the module answered an unreadable blob");
    return { blobId, size: length };
  }

  /** {@link Closed} */
  close(): Promise<void> {
    const { state } = this;
    if (state.kind === "fenced") return state.done;
    if (state.kind === "closed") return Promise.resolve();
    const done = Promise.withResolvers<void>();
    this.state = { kind: "fenced", done: done.promise };
    this.shutdown()
      .then(() => {
        this.state = { kind: "closed" };
      })
      .then(done.resolve, done.reject);
    return done.promise;
  }

  private async shutdown(): Promise<void> {
    this.background.remove();
    try {
      await this.client.ask({ kind: "stop" });
    } finally {
      try {
        await this.native.close(this.id);
      } finally {
        this.client.close(new EmbeddedClosedError("the store was closed"));
      }
    }
  }
}
