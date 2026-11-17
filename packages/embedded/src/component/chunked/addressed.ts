/**
 * A record's ops by the container each lands in ({@link Nesting}):
 *
 * ```text
 * addressed = uv(n) (uv(keys) str(key)* lp(row))*
 * ```
 *
 * `row` is a chunk row (`sequence/chunk/op.ts`, Row), its container's address beside it, the root
 * (`[]`) first.
 */
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Edited } from "../../sequence/chunk/fold";
import { Row } from "../../sequence/chunk/op";
import type { Nesting } from "../../../../../docs/spec/fields/kinds.yaml";

export class Addressed {
  static encode(this: void, edits: readonly Edited[]): Uint8Array {
    const out = new Bytes();
    Addressed.#write(out, edits);
    return out.finish();
  }

  static #write(out: Bytes, edits: readonly Edited[]): void {
    out.count(edits.length);
    for (const edited of edits) {
      out.count(edited.address.length);
      for (const key of edited.address) out.str(key);
      out.bytes(new Row(edited.ops).encode(Row.OWN));
    }
  }

  static decode(this: void, bytes: Uint8Array): Edited[] {
    const reader = new Reader(bytes);
    const edits = Addressed.#read(reader);
    reader.finish();
    return edits;
  }

  static #read(reader: Reader): Edited[] {
    const n = reader.count();
    const edits: Edited[] = [];
    for (let at = 0; at < n; at++) {
      const keys = reader.count();
      const address: string[] = [];
      for (let key = 0; key < keys; key++) address.push(reader.str());
      edits.push({ address, ops: Row.decode(reader.bytes(), Row.OWN).ops });
    }
    return edits;
  }
}
