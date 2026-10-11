import * as Y from "yjs";

import type { Subject } from "./subject";
import type { Patch } from "./trace";

/** Yjs, in JavaScript; its offsets count UTF-16 units, which the traces' code points match. */
export class YjsSubject implements Subject {
  readonly name = "yjs";
  readonly encodes = false;
  private doc = new Y.Doc();
  private sent = 0;
  private listening = false;

  static async open(): Promise<YjsSubject> {
    return new YjsSubject();
  }

  reset(): void {
    this.doc.destroy();
    this.doc = new Y.Doc();
    this.listening = false;
  }

  apply([index, remove, insert]: Patch): void {
    const text = this.doc.getText("text");
    this.doc.transact(() => {
      if (remove > 0) text.delete(index, remove);
      if (insert !== "") text.insert(index, insert);
    });
  }

  update(patch: Patch): number {
    if (!this.listening) {
      this.doc.on("update", (update: Uint8Array) => {
        this.sent = update.byteLength;
      });
      this.listening = true;
    }
    this.apply(patch);
    return this.sent;
  }

  save(): Uint8Array {
    return Y.encodeStateAsUpdate(this.doc);
  }

  load(saved: Uint8Array): void {
    this.reset();
    Y.applyUpdate(this.doc, saved);
  }

  text(): string {
    return this.doc.getText("text").toJSON();
  }
}
