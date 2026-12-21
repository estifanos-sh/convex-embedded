import { Writer } from "../../sequence/writer";
import { Hex } from "../../lib/digest";
import type { MutationCtx, QueryCtx } from "../server";
import { arrayBuffer } from "./bytes";
import type { Bound } from "../../../../../docs/spec/mutations/admission.yaml";
import type { Moved } from "../../../../../docs/spec/sync/peers.yaml";
import type { Diverged } from "../../../../../docs/spec/sync/drift.yaml";

/** {@link Moved} */
export interface Move {
  readonly from: number;
  readonly succeeds: string;
}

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
    { moved }: { readonly moved?: Move | undefined },
  ): Promise<void> {
    const last = await this.db
      .query("ancestry")
      .withIndex("by_root", (q) => q.eq("root", root))
      .order("desc")
      .first();
    const succeeds = moved === undefined ? undefined : Hex.decode(moved.succeeds);
    await this.db.insert("ancestry", {
      root,
      writer: arrayBuffer(writer.bytes),
      hex: writer.hex,
      ...(last === null ? {} : { prior: last.writer }),
      ...(identity === undefined ? {} : { identity }),
      ...(moved === undefined || succeeds === undefined
        ? {}
        : { from: moved.from, succeeds: arrayBuffer(succeeds) }),
    });
  }

  /** {@link Moved} */
  static async moved(db: QueryCtx["db"], hex: string): Promise<Move | undefined> {
    const row = await db
      .query("ancestry")
      .withIndex("by_hex", (q) => q.eq("hex", hex))
      .first();
    if (row?.from === undefined || row.succeeds === undefined) return undefined;
    return { from: row.from, succeeds: Hex.encode(new Uint8Array(row.succeeds)) };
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
    const succeeds = Hex.decode(hex);
    if (succeeds === undefined) return undefined;
    const row = await db
      .query("ancestry")
      .withIndex("by_succeeds", (q) => q.eq("succeeds", arrayBuffer(succeeds)))
      .first();
    if (row?.from === undefined) return undefined;
    return { writer: new Writer(new Uint8Array(row.writer)), from: row.from };
  }
}
