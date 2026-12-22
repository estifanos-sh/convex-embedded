import { v, type Infer } from "convex/values";

import { type Append, Keyrings } from "./keyring";
import { Taken } from "./sequenced/taken";
import type { Borne, Paged } from "../../../../docs/spec/sync/keys.yaml";

/** {@link Borne} */
export const stoodValidator = () =>
  v.object({
    table: v.string(),
    row: v.string(),
    lineaged: v.boolean(),
    stands: v.boolean(),
    keyless: v.boolean(),
    seats: v.array(v.string()),
    born: v.array(v.string()),
  });
export type Stood = Infer<ReturnType<typeof stoodValidator>>;

/** {@link Borne} */
export type Decision = { kind: "rooted"; calls: readonly Append[] } | { kind: "denied" };

/** {@link Borne} */
export class Carrier {
  constructor(
    private readonly calls: readonly Append[],
    private readonly stood: readonly Stood[],
  ) {}

  /** {@link Borne}, {@link Paged} */
  async decide(keyrings: Keyrings, inserts: string | undefined): Promise<Decision> {
    const denied: Decision = { kind: "denied" };
    if (inserts === undefined) return denied;
    const roots = new Set<string>();
    const rows = new Set<string>();
    const named: Array<{ table: string; row: string; keyed: boolean }> = [];
    let open: { kind: "none" } | { kind: "paged"; root: string } = { kind: "none" };
    for (const call of this.calls) {
      const ops = call.entries.map((bytes) => Keyrings.entry(bytes));
      const [first] = ops;
      const keys = ops.some(({ entry }) => entry.body.op.op === "key");
      if (first?.entry.body.op.op === "root") {
        const { op } = first.entry.body;
        if (op.name.kind !== "row") return denied;
        if (call.root !== undefined && call.root !== first.digest) return denied;
        const { table, row, keyed } = op.name;
        const key = `${table}\u0000${row}`;
        if (rows.has(key)) return denied;
        rows.add(key);
        named.push({ table, row, keyed });
        roots.add(first.digest);
        open = keys ? { kind: "none" } : { kind: "paged", root: first.digest };
        continue;
      }
      if (call.root === undefined || call.invite !== undefined || call.escrows !== undefined)
        return denied;
      const paging = open.kind === "paged" && open.root === call.root;
      const page = call.stage === undefined && call.wraps.length === 0 && !keys;
      const staged = call.stage !== undefined && call.stage.entries.length === 0;
      if (first === undefined && page && roots.has(call.root)) continue;
      if (!paging) return denied;
      if (first !== undefined && page) continue;
      if (first === undefined && staged && call.wraps.length > 0) continue;
      if (!staged || ops.length !== 1 || !keys) return denied;
      open = { kind: "none" };
    }
    const facts = new Map(this.stood.map((each) => [`${each.table}\u0000${each.row}`, each]));
    const inserted = new Set(Taken.decode(inserts));
    for (const { table, row, keyed } of named) {
      const stood = facts.get(`${table}\u0000${row}`);
      if (stood === undefined || !stood.lineaged || !stood.stands) return denied;
      if (!keyed && (!stood.keyless || !stood.seats.some((seat) => inserted.has(seat))))
        return denied;
      if (
        keyed &&
        !stood.born.some((id) => inserted.has(id)) &&
        !stood.seats.some((seat) => inserted.has(seat))
      )
        return denied;
      if ((await keyrings.rooted(table, row)) !== "unrooted") return denied;
    }
    return { kind: "rooted", calls: this.calls };
  }
}
