import { EmbeddedInvariantError } from "../lib/error";
import { reply } from "../storage/call";
import type { WasmInstance } from "./instance";
import type { Placed } from "../../../../docs/spec/runtime/pack/place.yaml";
import type { Installed } from "../../../../docs/spec/runtime/browser.yaml";

/** {@link Installed} {@link Placed} */
export class Verifier {
  private state: { kind: "open"; handle: number } | { kind: "finished" };

  constructor(
    private readonly instance: WasmInstance,
    file: string,
  ) {
    const name = new TextEncoder().encode(file);
    const handle = reply(
      instance.reply(instance.exports.pack_verifier_open(instance.put(name), name.length)),
      (input) => input.u32(),
    );
    this.state = { kind: "open", handle };
  }

  update(bytes: Uint8Array): void {
    const { instance } = this;
    if (instance.exports.pack_verifier_update(this.open, instance.put(bytes), bytes.length) !== 0)
      throw new EmbeddedInvariantError("a placed file's verification has ended");
  }

  /** {@link Installed} */
  finish(): void {
    const handle = this.open;
    this.state = { kind: "finished" };
    reply(this.instance.reply(this.instance.exports.pack_verifier_finish(handle)), () => undefined);
  }

  /** {@link Installed} */
  abandon(): void {
    if (this.state.kind === "finished") return;
    const { handle } = this.state;
    this.state = { kind: "finished" };
    this.instance.take(this.instance.exports.pack_verifier_finish(handle));
  }

  private get open(): number {
    if (this.state.kind === "finished")
      throw new EmbeddedInvariantError("a placed file's verification has ended");
    return this.state.handle;
  }
}
