/**
 * A field's reclaims ({@link AliasesLaw}): each writer a reclaim retired, mapped to the writer
 * that holds its frame now, resolved as each pair is added so a read is one lookup and never walks
 * a chain. A run's author is read through it, so a reclaim moves no run: its cost is its pairs, and
 * the set is bounded by the reclaims the field has seen. A version's tops carry it (`Roots`), so
 * the head, every version and every snapshot hold the same. `count (from to)*`, by `from`.
 * `crates/sequence/src/v2/aliases.rs` is the same.
 */
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { WRITER, Writer } from "../id";
import type { Aliases as AliasesLaw } from "../../../../../docs/spec/sync/reclaim.yaml";

const NONE = new Map<string, readonly [Writer, Writer]>();

export class Aliases {
  static readonly empty = new Aliases(NONE);

  /** Each retired writer, by its hex: itself and the writer holding its frame. */
  private constructor(readonly held: ReadonlyMap<string, readonly [Writer, Writer]>) {}

  /** The writer that holds `writer`'s frame now: itself unless a reclaim retired it. */
  of(writer: Writer): Writer {
    return this.held.get(writer.hex)?.[1] ?? writer;
  }

  /** These with `from` retired to `to`, every writer retired to `from` with it. */
  add(from: Writer, to: Writer): Aliases {
    const final = this.of(to);
    if (final.equals(from)) return this;
    const out = new Map<string, readonly [Writer, Writer]>();
    for (const [hex, [held, writer]] of this.held)
      out.set(hex, [held, writer.equals(from) ? final : writer]);
    out.set(from.hex, [from, final]);
    return new Aliases(out);
  }

  write(out: Bytes): void {
    const held = [...this.held.entries()].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
    out.count(held.length);
    for (const [, [from, to]] of held) {
      out.raw(from.bytes);
      out.raw(to.bytes);
    }
  }

  static read(this: void, reader: Reader): Aliases {
    const count = reader.count();
    if (count === 0) return Aliases.empty;
    const out = new Map<string, readonly [Writer, Writer]>();
    for (let at = 0; at < count; at++) {
      const from = new Writer(reader.take(WRITER).slice());
      out.set(from.hex, [from, new Writer(reader.take(WRITER).slice())]);
    }
    return new Aliases(out);
  }
}
