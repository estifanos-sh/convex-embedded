import { AppState, type NativeEventSubscription } from "react-native";

import { EmbeddedClosedError, EmbeddedInvariantError } from "../lib/error";
import { number, record, text } from "../lib/record";
import { Writer } from "../lib/writer";
import { writeInput, type CoreInput, type Transport } from "../storage/call";
import type { Host } from "../storage/host";
import { Peer } from "../storage/peer";
import { Performer, type Nearby } from "../storage/performer";
import type { Spec } from "../../../platforms/react-native/specs/NativeConvexEmbedded";
import type { Drained } from "../../../../docs/spec/storage/close.md";
import type { Edges } from "../../../../docs/spec/storage/durability.md";

export type BlobAnswer = { blobId: string; size: number } | { refused: string } | null;

/**
 * One open store of the native module, named to it by the number `open` answered. The library's
 * thread runs its core and performs its IO; this hands the core the application's inputs and
 * `client` the effects each turn leaves the application, in order. The store fences each time the
 * application moves to the background ({@link Edges}).
 */
export class StoreHandle implements Transport, Nearby {
  readonly client: Performer;
  private readonly background: NativeEventSubscription;

  private constructor(
    private readonly native: Spec,
    host: Host,
    private id = 0,
  ) {
    this.client = new Performer(this, host, new Peer(undefined, undefined, this, host), this);
    this.background = AppState.addEventListener("change", (state) => {
      if (state !== "background") return;
      this.client.ask({ kind: "flush" }).catch(() => undefined);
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

  /**
   * Writes the `size` bytes the transfer `op` reads, the file `key` names, to a file of the
   * store's own cache directory, answering its `file://` URL, or `null` when the store no longer
   * holds them all.
   */
  exportFile(
    key: string,
    op: number,
    size: number,
    contentType: string | null,
  ): Promise<string | null> {
    return this.native.exportFile(this.id, key, op, size, contentType);
  }

  advertise(key: Uint8Array, port: number): void {
    this.native.advertise(this.id, key, port);
  }

  browse(add: Uint8Array, drop: Uint8Array): void {
    this.native.browse(this.id, add, drop);
  }

  unadvertise(): void {
    this.native.unadvertise(this.id);
  }

  /** Removes a file `exportFile` wrote. */
  releaseFile(url: string): void {
    this.native.releaseFile(this.id, url);
  }

  /**
   * Appends the `size` bytes at `offset` of React Native's blob `blobId` to the stage the
   * transfer `op` fills, read in place from its blob module in pieces of `chunk` bytes, the last
   * one shorter.
   */
  importBlob(
    blobId: string,
    offset: number,
    size: number,
    op: number,
    chunk: number,
  ): Promise<void> {
    return this.native.importBlob(this.id, blobId, offset, size, op, chunk);
  }

  /**
   * Hands React Native's blob module the `size` bytes the transfer `op` reads, the file `key`
   * names, answering the blob's id and size, or `null` when the store no longer holds them all.
   * Android answers `refused` with the refusal's text instead when the Java heap cannot hold the
   * file's bytes.
   */
  async exportBlob(key: string, op: number, size: number): Promise<BlobAnswer> {
    const answer = record(await this.native.exportBlob(this.id, key, op, size));
    if (answer === undefined) return null;
    const refused = text(answer.refused);
    if (refused !== undefined) return { refused };
    const blobId = text(answer.blobId);
    const length = number(answer.size);
    if (blobId === undefined || length === undefined)
      throw new EmbeddedInvariantError("the module answered an unreadable blob");
    return { blobId, size: length };
  }

  /**
   * Stops the replication client, then closes the store, which answers every call asked before its
   * close ({@link Drained}); it resolves once its files are released, and only then refuses what a
   * call made since still waits on.
   */
  async close(): Promise<void> {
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
