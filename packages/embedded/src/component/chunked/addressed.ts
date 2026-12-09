/**
 * A record's ops by the container each lands in ({@link Composed}):
 *
 * ```text
 * addressed = uv(n) (uv(keys) str(key)* lp(row))*
 * ```
 *
 * `row` is a chunk row (`sequence/chunk/op.ts`, Row), its container's address beside it, the root
 * (`[]`) first, its record's writer's places spelled under the writer's tie, which no byte spells.
 */
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Edited } from "../../sequence/chunk/fold";
import { Row } from "../../sequence/chunk/op";
import type { Tie } from "../../sequence/chunk/tie";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";

export class Addressed {
  /** `edits` as their writer of tie `own` spells them. */
  static encode(this: void, edits: readonly Edited[], own: Tie): Uint8Array {
    const out = new Bytes();
    Addressed.#write(out, edits, own);
    return out.finish();
  }

  static #write(out: Bytes, edits: readonly Edited[], own: Tie): void {
    out.count(edits.length);
    for (const edited of edits) {
      out.count(edited.address.length);
      for (const key of edited.address) out.str(key);
      out.bytes(new Row(edited.ops).encode(Row.OWN, own));
    }
  }

  static decode(this: void, bytes: Uint8Array, own: Tie): Edited[] {
    const reader = new Reader(bytes);
    const edits = Addressed.#read(reader, own);
    reader.finish();
    return edits;
  }

  static #read(reader: Reader, own: Tie): Edited[] {
    const n = reader.count();
    const edits: Edited[] = [];
    for (let at = 0; at < n; at++) {
      const keys = reader.count();
      const address: string[] = [];
      for (let key = 0; key < keys; key++) address.push(reader.str());
      edits.push({ address, ops: Row.decode(reader.bytes(), Row.OWN, own).ops });
    }
    return edits;
  }
}
