/**
 * How a run names its writers, and the ties it has spelled: a record's by name below its call's
 * table of `names` places and by index past them ({@link Table}); a chunk's, an index's or a map's
 * by index alone, past one place, as a call of one place spells an index. A writer's tie follows
 * its slot the first time a section names it, as 8 big-endian bytes, and never again; a row's
 * own writer, place 0 of its table, spells none, for every reader knows the row's writer
 * ({@link Indexed}). `crates/sequence/src/chunk/codec.rs` (`Names`) is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Tie } from "./tie";
import type { Named as Table } from "../../../../../docs/spec/fields/ids.yaml";
import type { Indexed } from "../../../../../docs/spec/sync/peers.yaml";

export class Names {
  readonly #ties = new Map<number, Tie>();

  /** `own`, the row's writer's tie, none for a chunk's; `weighed`, a segment's weight, which
   * counts no tie, its chunk spelling each once. */
  constructor(
    readonly names: number,
    readonly past: number,
    readonly own?: Tie,
    readonly weighed = false,
  ) {}

  #held(writer: number): Tie | undefined {
    return writer === 0 && this.names > 0 && this.own !== undefined
      ? this.own
      : this.#ties.get(writer);
  }

  /** `tie` after writer `writer`'s slot, unless this section spelled it or derives it. */
  write(out: Bytes, writer: number, tie: Tie): void {
    if (this.weighed) return;
    const held = this.#held(writer);
    if (held === undefined) {
      this.#ties.set(writer, tie);
      out.raw(tie.encode());
    } else if (!held.equal(tie))
      throw new EmbeddedInvariantError("sequence: one writer's places under two ties");
  }

  read(reader: Reader, writer: number): Tie {
    const held = this.#held(writer);
    if (held !== undefined) return held;
    const tie = Tie.decode(reader.take(8), 0);
    this.#ties.set(writer, tie);
    return tie;
  }
}

/** A chunk's, an index's or a map's: no name, every tie spelled. */
export const indexed = (): Names => new Names(0, 1);
