import init, { Doc } from "diamond-types-web";
import diamondWasm from "diamond-types-web/dt_bg.wasm?url";

import type { Subject } from "./subject";
import type { Patch } from "./trace";

const AGENT = "race";

/** Diamond Types' published WASM build. */
export class DiamondSubject implements Subject {
  readonly name = "diamond-types";
  readonly encodes = false;
  private doc = new Doc(AGENT);

  static async open(): Promise<DiamondSubject> {
    await init(diamondWasm);
    return new DiamondSubject();
  }

  reset(): void {
    this.doc.free();
    this.doc = new Doc(AGENT);
  }

  apply([index, remove, insert]: Patch): void {
    if (remove > 0) this.doc.del(index, remove);
    if (insert !== "") this.doc.ins(index, insert);
  }

  update(patch: Patch): number {
    const before = this.doc.getLocalVersion();
    this.apply(patch);
    return this.doc.getPatchSince(before).byteLength;
  }

  save(): Uint8Array {
    return this.doc.toBytes();
  }

  load(saved: Uint8Array): void {
    this.doc.free();
    this.doc = Doc.fromBytes(saved, AGENT);
  }

  text(): string {
    return this.doc.get();
  }
}
