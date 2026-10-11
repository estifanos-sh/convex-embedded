import { initSync, LoroDoc } from "loro-crdt/web";
import loroWasm from "loro-crdt/web/loro_wasm_bg.wasm?url";

import type { Subject } from "./subject";
import type { Patch } from "./trace";

/** Loro's published WASM build. */
export class LoroSubject implements Subject {
  readonly name = "loro";
  readonly encodes = false;
  private doc = new LoroDoc();
  private sent = 0;
  private unsubscribe: (() => void) | undefined;

  static async open(): Promise<LoroSubject> {
    initSync({ module: await (await fetch(loroWasm)).arrayBuffer() });
    return new LoroSubject();
  }

  reset(): void {
    this.unsubscribe?.();
    this.unsubscribe = undefined;
    this.doc.free();
    this.doc = new LoroDoc();
  }

  apply([index, remove, insert]: Patch): void {
    const text = this.doc.getText("text");
    if (remove > 0) text.delete(index, remove);
    if (insert !== "") text.insert(index, insert);
    this.doc.commit();
  }

  update(patch: Patch): number {
    this.unsubscribe ??= this.doc.subscribeLocalUpdates((update) => {
      this.sent = update.byteLength;
    });
    this.apply(patch);
    return this.sent;
  }

  save(): Uint8Array {
    return this.doc.export({ mode: "snapshot" });
  }

  load(saved: Uint8Array): void {
    this.unsubscribe?.();
    this.unsubscribe = undefined;
    this.doc.free();
    this.doc = LoroDoc.fromSnapshot(saved);
  }

  text(): string {
    return this.doc.getText("text").toString();
  }
}
