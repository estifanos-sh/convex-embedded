import { EmbeddedInvariantError } from "../lib/error";
import { reply } from "../storage/call";
import type { WasmInstance } from "./instance";
import type { Browser } from "../../../../docs/spec/runtime/pack/placing.md";

/**
 * The core's verification of one pack file the worker is placing ({@link Browser}):
 * each chunk is handed over as it is written, so the file is hashed once, as it streams in, and
 * never read back. The core's slot is freed by `finish`, or by `abandon` when the placing fails.
 */
export class Verifier {
  private handle: number | undefined;

  constructor(
    private readonly instance: WasmInstance,
    file: string,
  ) {
    const name = new TextEncoder().encode(file);
    this.handle = reply(
      instance.reply(instance.exports.pack_verifier_open(instance.put(name), name.length)),
      (input) => input.u32(),
    );
  }

  update(bytes: Uint8Array): void {
    const { instance } = this;
    if (instance.exports.pack_verifier_update(this.open, instance.put(bytes), bytes.length) !== 0)
      throw new EmbeddedInvariantError("a placed file's verification has ended");
  }

  /** Ends the verification; throws unless the bytes handed over are the ones the name spells. */
  finish(): void {
    const handle = this.open;
    this.handle = undefined;
    reply(this.instance.reply(this.instance.exports.pack_verifier_finish(handle)), () => undefined);
  }

  /** Ends a verification whose file was not placed, its answer unread. */
  abandon(): void {
    if (this.handle === undefined) return;
    this.instance.take(this.instance.exports.pack_verifier_finish(this.handle));
    this.handle = undefined;
  }

  private get open(): number {
    if (this.handle === undefined)
      throw new EmbeddedInvariantError("a placed file's verification has ended");
    return this.handle;
  }
}
