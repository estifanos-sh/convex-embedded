import {
  fieldLineageKey,
  unhex,
  identityKeyFromSnapshot,
  provisionalLineage,
} from "../../merge/identity";
import type { Doc, MutationCtx } from "../server";

type Address = { table: string; rowId: string; field: string };
type Settlement = {
  mutationId: string;
  inserts: readonly { ordinal: number; table: string; id: string }[];
};

/**
 * The durable identity of a field across its epochs: its final key, and the provisional key a
 * replica named it by before the row it belongs to was inserted.
 */
export class Lineage {
  constructor(private readonly ctx: MutationCtx) {}

  async read(address: Address): Promise<Doc<"lineages"> | null> {
    const { table, rowId, field } = address;
    const finalKey = await fieldLineageKey({ kind: "final", table, rowId, field });
    return await this.ctx.db
      .query("lineages")
      .withIndex("by_finalkey", (q) => q.eq("finalKey", finalKey))
      .unique();
  }

  async ensure(address: Address, epoch: number, settlement?: Settlement) {
    if (!Number.isSafeInteger(epoch) || epoch < 0)
      throw new Error("merge lineage epoch is invalid.");
    const { table, rowId, field } = address;
    const finalKey = await fieldLineageKey({ kind: "final", table, rowId, field });
    const insert = this.#inserted(settlement, address);
    let key = finalKey;
    if (insert !== undefined) {
      const identity = await identityKeyFromSnapshot(await this.ctx.auth.getUserIdentity());
      const provisional = await provisionalLineage(
        unhex(identity.slice(3)),
        insert.mutationId,
        insert.ordinal,
        address.table,
        address.field,
      );
      key = await fieldLineageKey({ kind: "provisional", digest: unhex(provisional.slice(3)) });
    }
    const prior = await this.ctx.db
      .query("lineages")
      .withIndex("by_finalkey", (q) => q.eq("finalKey", finalKey))
      .unique();
    if (prior) {
      if (insert !== undefined && prior.key !== key)
        throw new Error("merge field lineage cannot be rebound.");
      if (epoch < prior.epoch) throw new Error("merge field lineage epoch cannot go backwards.");
      if (epoch > prior.epoch) await this.ctx.db.patch("lineages", prior._id, { epoch });
      return { ...prior, epoch };
    }
    const aliased = await this.ctx.db
      .query("lineages")
      .withIndex("by_key", (q) => q.eq("key", key))
      .unique();
    if (aliased) throw new Error("merge provisional lineage already resolves to another field.");
    const value = { key, finalKey, table, rowId, field, epoch };
    const id = await this.ctx.db.insert("lineages", value);
    return { _id: id, ...value };
  }

  #inserted(settlement: Settlement | undefined, address: Address) {
    if (!settlement) return undefined;
    const targets = new Set<string>();
    let match: Settlement["inserts"][number] | undefined;
    for (const [ordinal, insert] of settlement.inserts.entries()) {
      if (insert.ordinal !== ordinal) {
        throw new Error("merge settlement insert ordinals must match their array positions.");
      }
      const target = JSON.stringify([insert.table, insert.id]);
      if (targets.has(target)) {
        throw new Error("merge settlement inserts must identify unique rows.");
      }
      targets.add(target);
      if (insert.table === address.table && insert.id === address.rowId) match = insert;
    }
    return match ? { ...match, mutationId: settlement.mutationId } : undefined;
  }
}
