/**
 * What travels: a record's changes, positional at the version it was authored against (protocol
 * §3.1), and a canonical entry's ops, carrying the ids they expect and mint (§3.3).
 * `crates/proto/src/op.rs` is the same, byte for byte.
 */
import { Bytes, Read } from "./codec";
import { Scalar, Writer } from "./id";

export type Change =
  | { readonly kind: "delete"; readonly rank: number; readonly len: number }
  | { readonly kind: "insert"; readonly rank: number; readonly text: string };

export type Op =
  | { readonly kind: "delete"; readonly rank: number; readonly len: number; readonly first: Scalar }
  | {
      readonly kind: "insert";
      readonly rank: number;
      readonly left: Scalar | undefined;
      readonly first: Scalar;
      readonly text: string;
    };

const scalar = (read: Read): Scalar => Scalar.decode(read.bytes()) ?? read.refuse("a scalar id");

export class Record {
  constructor(
    readonly counter: number,
    readonly base: number,
    /** The first clock the record's inserts mint, in order. */
    readonly clock: number,
    readonly changes: readonly Change[],
  ) {}

  /** The scalars `changes` insert: the clocks a record of them mints. */
  static minted(changes: readonly Change[]): number {
    let minted = 0;
    for (const change of changes)
      if (change.kind === "insert") for (const _ of change.text) minted++;
    return minted;
  }

  static changes(changes: readonly Change[], out: Bytes = new Bytes()): Uint8Array {
    out.u64(changes.length);
    for (const change of changes) {
      out.byte(change.kind === "delete" ? 0 : 1);
      out.u64(change.rank);
      if (change.kind === "delete") out.u64(change.len);
      else out.str(change.text);
    }
    return out.finish();
  }

  static #read(read: Read): Change[] {
    const count = read.u64();
    const changes: Change[] = [];
    for (let at = 0; at < count; at++)
      changes.push(
        read.byte() === 0
          ? { kind: "delete", rank: read.u64(), len: read.u64() }
          : { kind: "insert", rank: read.u64(), text: read.str() },
      );
    return changes;
  }

  /** The changes `Record.changes` wrote. */
  static parse(bytes: Uint8Array): Change[] {
    const read = new Read(bytes);
    const changes = Record.#read(read);
    read.finish();
    return changes;
  }

  static decode(bytes: Uint8Array): Record {
    const read = new Read(bytes);
    const counter = read.u64();
    const base = read.u64();
    const clock = read.u64();
    const changes = Record.#read(read);
    read.finish();
    return new Record(counter, base, clock, changes);
  }
}

export class Entry {
  constructor(
    readonly seq: number,
    readonly writer: Writer,
    readonly counter: number,
    readonly root: Uint8Array,
    readonly ops: readonly Op[],
  ) {}

  encode(): Uint8Array {
    const out = new Bytes();
    out.u64(this.seq);
    out.bytes(this.writer.bytes);
    out.u64(this.counter);
    out.bytes(this.root);
    out.u64(this.ops.length);
    for (const op of this.ops) {
      out.byte(op.kind === "delete" ? 0 : 1);
      out.u64(op.rank);
      if (op.kind === "delete") {
        out.u64(op.len);
        out.bytes(op.first.bytes);
      } else {
        if (op.left === undefined) out.byte(0);
        else {
          out.byte(1);
          out.bytes(op.left.bytes);
        }
        out.bytes(op.first.bytes);
        out.str(op.text);
      }
    }
    return out.finish();
  }

  static decode(bytes: Uint8Array): Entry {
    const read = new Read(bytes);
    const seq = read.u64();
    const writer = new Writer(read.bytes());
    const counter = read.u64();
    const root = read.bytes();
    const count = read.u64();
    const ops: Op[] = [];
    for (let at = 0; at < count; at++) {
      if (read.byte() === 0) {
        const rank = read.u64();
        const len = read.u64();
        ops.push({ kind: "delete", rank, len, first: scalar(read) });
      } else {
        const rank = read.u64();
        const left = read.byte() === 1 ? scalar(read) : undefined;
        const first = scalar(read);
        ops.push({ kind: "insert", rank, left, first, text: read.str() });
      }
    }
    read.finish();
    return new Entry(seq, writer, counter, root, ops);
  }
}
