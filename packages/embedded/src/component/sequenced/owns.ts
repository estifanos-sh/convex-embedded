import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Writer } from "../../sequence/id";
import type { Fix, Own } from "../../sequence/op";
import { decodeHead, encodeHead, readPath, writePath } from "../../sequence/op";
import { Writers } from "../../sequence/v2/codec";

/**
 * A merged record as its writer's branch replays it (`Own`): the base it was authored on, the first
 * clock it minted, its edits, and the repairs its `B` made of the writer's earlier records (`Fix`),
 * which a log row keeps beside its entry so a later push on that branch replays it as authored.
 */
export class Owns {
  /** `count fix*`, their ids one message's (`Writers`). */
  static fixes(this: void, fixes: readonly Fix[]): Uint8Array {
    return Bytes.encode((out) => {
      const ids = new Writers();
      out.count(fixes.length);
      for (const fix of fixes) {
        out.u64(BigInt(fix.after));
        writePath(out, fix.path, ids);
        ids.optId(out, fix.parent);
        out.u32(fix.pos);
        out.bool(fix.retract);
      }
    });
  }

  static parse(this: void, bytes: Uint8Array): Fix[] {
    const reader = new Reader(bytes);
    const fixes = Owns.#fixes(reader);
    reader.finish();
    return fixes;
  }

  static #fixes(reader: Reader): Fix[] {
    const ids = new Writers();
    const fixes: Fix[] = [];
    const count = reader.count();
    for (let at = 0; at < count; at++) {
      const after = Number(reader.u64());
      const path = readPath(reader, ids);
      const parent = ids.readOptId(reader);
      fixes.push({ after, path, parent, pos: reader.u32(), retract: reader.bool() });
    }
    return fixes;
  }

  static encode(this: void, own: Own): Uint8Array {
    return encodeHead({
      base: own.base,
      clock: own.clock,
      edits: own.edits,
      fixes: Owns.fixes(own.fixes),
      resolved: [],
    });
  }

  static decode(this: void, writer: Writer, counter: number, bytes: Uint8Array): Own {
    const { base, clock, edits, fixes } = decodeHead(bytes);
    return { counter, base, clock, writer, edits, fixes: Owns.parse(fixes) };
  }
}
