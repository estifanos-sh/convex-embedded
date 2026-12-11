/** {@link Table} {@link Indexed} */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Tie } from "./tie";
import type { Named as Table } from "../../../../../docs/spec/fields/ids.yaml";
import type { Indexed } from "../../../../../docs/spec/sync/peers.yaml";

export class Names {
  readonly #ties = new Map<number, Tie>();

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

export const indexed = (): Names => new Names(0, 1);
