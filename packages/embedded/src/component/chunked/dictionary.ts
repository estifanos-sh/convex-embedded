/** {@link Indexed} */
import type { Id } from "../server";
import { Authors } from "./authors";
import type { Fields, Reads } from "./store";
import type { Indexed, Placed } from "../../../../../docs/spec/sync/peers.yaml";

/** {@link Indexed} */
export type Last = NonNullable<Fields<"chunkHeads">["last"]>;

export interface Entry {
  readonly index: number;
  /** {@link Placed} */
  readonly folded?: number;
  readonly name?: Id<"chunkNames">;
}

/** {@link Indexed} */
export class Dictionary {
  constructor(
    private readonly reads: Pick<Reads, "name" | "named">,
    private readonly field: string,
    private readonly head: { readonly last?: Last } | null,
  ) {}

  async read(writer: string): Promise<Entry | undefined> {
    if (this.head === null) return undefined;
    const { last } = this.head;
    if (last?.writer === writer) return last;
    if (last === undefined && !Authors.deployed(writer)) return undefined;
    const name = await this.reads.name(this.field, writer);
    if (name === null) return undefined;
    const { index, folded, _id } = name;
    return { index, name: _id, ...(folded === undefined ? {} : { folded }) };
  }

  async writer(index: number): Promise<string | undefined> {
    const last = this.head?.last;
    if (last?.index === index) return last.writer;
    return (await this.reads.named(this.field, index))?.writer;
  }
}
