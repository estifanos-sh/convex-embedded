import { Head } from "../walker/head";
import type { Subject } from "./subject";
import type { Patch } from "./trace";

const encoder = new TextEncoder();

/**
 * The v2 engine in TypeScript (`src/sequence/v2`), as the deployment places a device's text
 * records: each patch a record resolved at the head and placed there (`walker/head.ts`). Its
 * update is the record's resolved edits, as the native race's `V2` spells them.
 */
export class TypeScriptSubject implements Subject {
  readonly name = "v2-ts";
  readonly encodes = true;
  #head = new Head();

  static async open(): Promise<TypeScriptSubject> {
    return new TypeScriptSubject();
  }

  reset(): void {
    this.#head = new Head();
  }

  apply(patch: Patch): void {
    this.update(patch);
  }

  update([index, remove, insert]: Patch): number {
    return this.#head.apply(index, remove, insert);
  }

  save(): Uint8Array {
    return encoder.encode(this.text());
  }

  load(saved: Uint8Array): void {
    this.reset();
    const text = new TextDecoder().decode(saved);
    if (text !== "") this.#head.apply(0, 0, text);
  }

  text(): string {
    return this.#head.text;
  }
}
