import { Rows } from "../lib/rows";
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
    born: v.array(v.string()),
  });
export type Stood = Infer<ReturnType<typeof stoodValidator>>;

/** {@link Borne} */
export type Decision =
  | { kind: "rooted"; calls: readonly Append[]; rows: Rows<true> }
  | { kind: "denied" };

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
    const rows = new Rows<true>();
    const named: Array<{ table: string; row: string; keyed: boolean }> = [];
    for (const call of this.calls) {
      const ops = call.entries.map((bytes) => Keyrings.entry(bytes));
      const [first] = ops;
      if (first?.entry.body.op.op !== "root") return denied;
      const { op } = first.entry.body;
      if (
        op.name.kind !== "row" ||
        call.root !== undefined ||
        call.wraps.length > 0 ||
        call.senders.length > 0 ||
        call.stage !== undefined ||
        call.invite !== undefined ||
        call.escrows !== undefined ||
        ops.length > 2 ||
        (ops[1] !== undefined && ops[1].entry.body.op.op !== "succeeds")
      )
        return denied;
      const { table, row, keyed } = op.name;
      if (rows.has(table, row)) return denied;
      rows.set(table, row, true);
      named.push({ table, row, keyed });
    }
    const facts = new Rows<(typeof this.stood)[number]>();
    for (const each of this.stood) facts.set(each.table, each.row, each);
    const inserted = new Set(Taken.decode(inserts));
    for (const { table, row, keyed } of named) {
      const stood = facts.get(table, row);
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
    return { kind: "rooted", calls: this.calls, rows };
  }
}
