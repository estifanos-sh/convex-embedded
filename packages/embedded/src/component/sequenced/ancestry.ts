import { Writer } from "../../sequence/writer";
import { Hex } from "../../lib/digest";
import type { MutationCtx, QueryCtx } from "../server";
import { arrayBuffer } from "./bytes";
import type { Bound } from "../../../../../docs/spec/mutations/admission.yaml";
import type { Moved } from "../../../../../docs/spec/sync/peers.yaml";
import type { Diverged } from "../../../../../docs/spec/sync/drift.yaml";

/** {@link Moved} */
export interface Successor {
  readonly writer: Writer;
  readonly from: number;
}

/** {@link Bound} */
export class Ancestry {
  constructor(private readonly db: MutationCtx["db"]) {}

  /** {@link Moved} */
  async file(
    root: string,
    writer: Writer,
    identity: string | undefined,
    { from }: { readonly from?: number | undefined },
  ): Promise<void> {
    const last = await this.db
      .query("ancestry")
      .withIndex("by_root", (q) => q.eq("root", root))
      .order("desc")
      .first();
    await this.db.insert("ancestry", {
      root,
      writer: arrayBuffer(writer.bytes),
      hex: writer.hex,
      ...(last === null ? {} : { prior: last.writer }),
      ...(identity === undefined ? {} : { identity }),
      ...(from === undefined || last === null ? {} : { from }),
    });
  }

  /** {@link Diverged} */
  static async filed(db: QueryCtx["db"], hex: string): Promise<boolean> {
    const row = await db
      .query("ancestry")
      .withIndex("by_hex", (q) => q.eq("hex", hex))
      .first();
    return row !== null;
  }

  /** {@link Moved} */
  static async next(db: QueryCtx["db"], hex: string): Promise<Successor | undefined> {
    const prior = Hex.decode(hex);
    if (prior === undefined) return undefined;
    const row = await db
      .query("ancestry")
      .withIndex("by_prior", (q) => q.eq("prior", arrayBuffer(prior)))
      .first();
    if (row?.from === undefined) return undefined;
    return { writer: new Writer(new Uint8Array(row.writer)), from: row.from };
  }
}
