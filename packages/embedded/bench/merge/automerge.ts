import * as Automerge from "@automerge/automerge/slim";
import automergeWasm from "@automerge/automerge/automerge.wasm?url";

import type { Subject } from "./subject";
import type { Patch } from "./trace";

type Text = { text: string };

/** Automerge's published WASM build, through its immutable document API. */
export class AutomergeSubject implements Subject {
  readonly name = "automerge";
  readonly encodes = false;
  private doc: Automerge.Doc<Text>;

  private constructor() {
    this.doc = Automerge.from<Text>({ text: "" });
  }

  static async open(): Promise<AutomergeSubject> {
    await Automerge.initializeWasm(automergeWasm);
    return new AutomergeSubject();
  }

  reset(): void {
    Automerge.free(this.doc);
    this.doc = Automerge.from<Text>({ text: "" });
  }

  apply([index, remove, insert]: Patch): void {
    this.doc = Automerge.change(this.doc, (doc) => {
      Automerge.splice(doc, ["text"], index, remove, insert);
    });
  }

  update(patch: Patch): number {
    this.apply(patch);
    return Automerge.getLastLocalChange(this.doc)?.byteLength ?? 0;
  }

  save(): Uint8Array {
    return Automerge.save(this.doc);
  }

  load(saved: Uint8Array): void {
    Automerge.free(this.doc);
    this.doc = Automerge.load<Text>(saved);
  }

  text(): string {
    return this.doc.text;
  }
}
