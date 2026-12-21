import { v, type Infer } from "convex/values";

import { type Append, Keyrings } from "./keyring";
import { Taken } from "./sequenced/taken";
import type { Borne } from "../../../../docs/spec/sync/keys.yaml";

/** {@link Borne} */
export const stoodValidator = () =>
  v.object({
    table: v.string(),
    row: v.string(),
    lineaged: v.boolean(),
    stands: v.boolean(),
    keyless: v.boolean(),
    seats: v.array(v.string()),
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

  /** {@link Borne} */
  async decide(keyrings: Keyrings, inserts: string | undefined): Promise<Decision> {
    const denied: Decision = { kind: "denied" };
    if (inserts === undefined) return denied;
    const roots = new Set<string>();
    const rows = new Set<string>();
    const named: Array<{ table: string; row: string; keyed: boolean }> = [];
    for (const call of this.calls) {
      const [first] = call.entries;
      if (first === undefined) {
        if (
          call.root === undefined ||
          !roots.has(call.root) ||
          call.wraps.length > 0 ||
          call.stage !== undefined ||
          call.invite !== undefined ||
          call.escrows !== undefined
        )
          return denied;
        continue;
      }
      const { entry, digest } = Keyrings.entry(first);
      const { op } = entry.body;
      if (op.op !== "root" || op.name.kind !== "row") return denied;
      if (call.root !== undefined && call.root !== digest) return denied;
      const { table, row, keyed } = op.name;
      const key = `${table}\u0000${row}`;
      if (rows.has(key)) return denied;
      rows.add(key);
      named.push({ table, row, keyed });
      roots.add(digest);
    }
    const facts = new Map(this.stood.map((each) => [`${each.table}\u0000${each.row}`, each]));
    const inserted = new Set(Taken.decode(inserts));
    for (const { table, row, keyed } of named) {
      const stood = facts.get(`${table}\u0000${row}`);
      if (stood === undefined || !stood.lineaged || !stood.stands) return denied;
      if (!keyed && (!stood.keyless || !stood.seats.some((seat) => inserted.has(seat))))
        return denied;
      if ((await keyrings.rooted(table, row)) !== "unrooted") return denied;
    }
    return { kind: "rooted", calls: this.calls };
  }
}
