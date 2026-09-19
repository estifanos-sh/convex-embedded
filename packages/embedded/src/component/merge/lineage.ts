import type { DataModelFromSchemaDefinition, GenericMutationCtx } from "convex/server";
import type schema from "../schema";
import {
  fieldLineageKey,
  fromHex,
  identityKeyFromSnapshot,
  provisionalLineage,
} from "../../merge/identity";

type Context = GenericMutationCtx<DataModelFromSchemaDefinition<typeof schema>>;
type Address = { table: string; rowId: string; field: string };
type Settlement = {
  mutationId: string;
  inserts: readonly { ordinal: number; table: string; id: string }[];
};

function insertedAddress(settlement: Settlement | undefined, address: Address) {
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

export async function lineageRead(ctx: Context, address: Address) {
  const { table, rowId, field } = address;
  const finalKey = await fieldLineageKey({ kind: "final", table, rowId, field });
  return await ctx.db
    .query("lineages")
    .withIndex("by_finalkey", (q) => q.eq("finalKey", finalKey))
    .unique();
}

export async function lineageEnsure(
  ctx: Context,
  address: Address,
  epoch: number,
  settlement?: Settlement,
) {
  if (!Number.isSafeInteger(epoch) || epoch < 0) throw new Error("merge lineage epoch is invalid.");
  const { table, rowId, field } = address;
  const finalKey = await fieldLineageKey({ kind: "final", table, rowId, field });
  const insert = insertedAddress(settlement, address);
  let key = finalKey;
  if (insert !== undefined) {
    const identity = await identityKeyFromSnapshot(await ctx.auth.getUserIdentity());
    const provisional = await provisionalLineage(
      fromHex(identity.slice(3)),
      insert.mutationId,
      insert.ordinal,
      address.table,
      address.field,
    );
    key = await fieldLineageKey({ kind: "provisional", digest: fromHex(provisional.slice(3)) });
  }
  const prior = await ctx.db
    .query("lineages")
    .withIndex("by_finalkey", (q) => q.eq("finalKey", finalKey))
    .unique();
  if (prior) {
    if (insert !== undefined && prior.key !== key)
      throw new Error("merge field lineage cannot be rebound.");
    if (epoch < prior.epoch) throw new Error("merge field lineage epoch cannot go backwards.");
    if (epoch > prior.epoch) await ctx.db.patch("lineages", prior._id, { epoch });
    return { ...prior, epoch };
  }
  const aliased = await ctx.db
    .query("lineages")
    .withIndex("by_key", (q) => q.eq("key", key))
    .unique();
  if (aliased) throw new Error("merge provisional lineage already resolves to another field.");
  const value = { key, finalKey, table, rowId, field, epoch };
  const id = await ctx.db.insert("lineages", value);
  return { _id: id, ...value };
}
