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
  static #carries(
    this: void,
    stood: Stood | undefined,
    keyed: boolean,
    inserted: ReadonlySet<string | null>,
  ): boolean {
    if (stood === undefined || !stood.lineaged || !stood.stands) return false;
    const seated = stood.seats.some((seat) => inserted.has(seat));
    return keyed ? seated || stood.born.some((id) => inserted.has(id)) : stood.keyless && seated;
  }

  /** {@link Borne} */
  async decide(
    keyrings: Keyrings,
    inserts: string | undefined,
    seals: (table: string) => boolean = () => true,
  ): Promise<Decision> {
    const denied: Decision = { kind: "denied" };
    if (inserts === undefined) return denied;
    const rows = new Rows<true>();
    const named: Array<{ call: Append; table: string; row: string; keyed: boolean }> = [];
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
      named.push({ call, table, row, keyed });
    }
    const facts = new Rows<(typeof this.stood)[number]>();
    for (const each of this.stood) facts.set(each.table, each.row, each);
    const inserted = new Set(Taken.decode(inserts));
    const unfiled = await keyrings.unfiled(this.calls);
    const appended = new Set(unfiled);
    const dropped = new Set<Append>();
    for (const { call, table, row, keyed } of named) {
      const carries = Carrier.#carries(facts.get(table, row), keyed, inserted);
      // docs/spec/sync/keys.yaml, Borne
      if (!appended.has(call)) {
        if (!carries) rows.delete(table, row);
        continue;
      }
      const rooted = await keyrings.rooted(table, row);
      if (carries && rooted === "unrooted") continue;
      // docs/spec/sync/keys.yaml, Borne
      if (
        rooted !== (keyed ? "keyed" : "keyless") ||
        (keyed && seals(table)) ||
        !(carries || (await keyrings.find(call.principal, { table, row }, undefined)).length > 0)
      )
        return denied;
      dropped.add(call);
      rows.delete(table, row);
    }
    return { kind: "rooted", calls: unfiled.filter((call) => !dropped.has(call)), rows };
  }
}
