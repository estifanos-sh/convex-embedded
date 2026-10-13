import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { ID, Id, type Writer } from "../../sequence/id";
import type { Fix, Own } from "../../sequence/lanes";
import { decodeEdits, editBytes, readPath, writePath } from "../../sequence/op";

/**
 * A merged record as its writer's branch replays it (`Own`): the base it was authored on, the first
 * clock it minted, its edits, and the repairs its `B` made of the writer's earlier records (§3.3),
 * which a log row keeps beside its entry so a later push on that branch replays it as authored.
 */
export class Owns {
  static fixes(this: void, fixes: readonly Fix[]): Uint8Array {
    return Bytes.encode((out) => {
      out.count(fixes.length);
      for (const fix of fixes) {
        out.u64(BigInt(fix.after));
        writePath(out, fix.path);
        if (fix.parent === undefined) out.byte(0);
        else {
          out.byte(1);
          out.raw(fix.parent.bytes);
        }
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
    const fixes: Fix[] = [];
    const count = reader.count();
    for (let at = 0; at < count; at++) {
      const after = Number(reader.u64());
      const path = readPath(reader);
      const parent = reader.bool()
        ? (Id.decode(reader.take(ID)) ?? reader.refuse("an id"))
        : undefined;
      fixes.push({ after, path, parent, pos: reader.u32(), retract: reader.bool() });
    }
    return fixes;
  }

  static encode(this: void, own: Own): Uint8Array {
    return Bytes.encode((out) => {
      out.u64(BigInt(own.base));
      out.u64(BigInt(own.clock));
      out.bytes(editBytes(own.edits));
      out.bytes(Owns.fixes(own.fixes));
    });
  }

  static decode(this: void, writer: Writer, counter: number, bytes: Uint8Array): Own {
    const reader = new Reader(bytes);
    const base = Number(reader.u64());
    const clock = Number(reader.u64());
    const edits = decodeEdits(reader.bytes());
    const fixes = Owns.parse(reader.bytes());
    reader.finish();
    return { counter, base, clock, writer, edits, fixes };
  }
}
