/** A placement's tag and an override's target (architecture v2 §3.1). */
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import type { Id } from "../id";

/**
 * Where an entry placed something: its seq, and the op's index within the entry. Tags compare
 * whole, seq first.
 */
export class Tag {
  constructor(
    readonly seq: number,
    readonly op: number,
  ) {}

  static compare(this: void, a: Tag, b: Tag): number {
    return a.seq !== b.seq ? a.seq - b.seq : a.op - b.op;
  }

  /** `u64(seq) u32(op)`. */
  write(out: Bytes): void {
    out.count(this.seq);
    out.u32(this.op);
  }

  static read(this: void, reader: Reader): Tag {
    const seq = reader.u64();
    if (seq > BigInt(Number.MAX_SAFE_INTEGER)) reader.refuse("a seq");
    return new Tag(Number(seq), reader.u32());
  }

  equals(other: Tag | undefined): boolean {
    return other !== undefined && this.seq === other.seq && this.op === other.op;
  }

  /** The newer of two, either absent. */
  static newest(this: void, a: Tag | undefined, b: Tag | undefined): Tag | undefined {
    if (a === undefined) return b;
    if (b === undefined) return a;
    return Tag.compare(a, b) >= 0 ? a : b;
  }

  /** The older of two, either absent. */
  static oldest(this: void, a: Tag | undefined, b: Tag | undefined): Tag | undefined {
    if (a === undefined) return b;
    if (b === undefined) return a;
    return Tag.compare(a, b) <= 0 ? a : b;
  }
}

/**
 * An override: where its author's branch holds a run that the shared order places elsewhere, at
 * the container's start or right after a placement.
 */
export type Under = { readonly kind: "start" } | { readonly kind: "after"; readonly id: Id };
