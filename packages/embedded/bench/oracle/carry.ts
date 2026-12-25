/**
 * `carry`'s `wide` row: one record naming every field of one row (or one field of each of many
 * rows) through `component/chunked/push.ts`'s `Push` over the deployment's call path, unstarted
 * and started, counted in the store's index ranges and point reads, its check, log and hold among
 * them (docs/spec/fields/log.yaml, Prepared; docs/spec/fields/merge.yaml, Reads). Each field is a
 * list whose row holds items without ids, so `render(S)`, which stamps them, is never the row's
 * value and every field is handed.
 */
import { type Value } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { Lineage } from "../../src/component/sequenced/lineage";
import { digest } from "../../src/component/chunked/version";
import { type HeldField } from "../../src/server/batch";
import type { Left } from "../../src/component/chunked/heads";
import { Carried as Run } from "./carried";
import type { Kind } from "../../src/sequence/schema";
import { Deployment } from "./deployment";
import { type Ctx, type Doc, Versions } from "./store";

const TABLE = "notes";
const WRITER = "c1".repeat(16);
const ITEMS: Value = [
  { k: "t1", v: 0 },
  { k: "t2", v: 1 },
];
/** What a record's handler left of a held field, as its run hands it to `fields.push`. */
const UNWRITTEN: Left = { kind: "unwritten" };
/** A held field's kind and the items without ids its rows hold, which `render(S)` stamps. */
export interface Shape {
  readonly kind: Kind;
  readonly items: Value;
}

/** A list of maps declaring no nested container: one container. */
const LIST: Shape = { kind: { kind: "list", item: { kind: "map", fields: [] } }, items: ITEMS };

interface Spent {
  readonly ranges: number;
  readonly gets: number;
}

/** Whether a call before the record's named every field of the rows it names and held it, which
 * started each. */
export type Stand = "unstarted" | "started";

/** One record naming every held field of each of its rows: what the call spends on them by phase,
 * in index ranges and point reads. */
export interface Wide {
  /** The call's read of its rows. */
  readonly check: Spent;
  /** The call's `chunks/log`. */
  readonly log: Spent;
  /** The fold of every field in the call's write: its rows' reads and `chunks/hold`. */
  readonly hold: Spent;
  /** The documents the call wrote, by table, each write counted once as Convex counts them. */
  readonly written: Readonly<Record<string, number>>;
}

export class Carry {
  /** `shape`: the held fields' kind and the items without ids each row holds. */
  constructor(
    private readonly fields: number,
    private readonly rows = 1,
    private readonly shape: Shape = LIST,
  ) {}

  static #row(this: void, at: number): string {
    return `${TABLE}:${at + 1}`;
  }

  get #names(): string[] {
    return Array.from({ length: this.fields }, (_, at) => `f${at}`);
  }

  #outside(table: string, id: string): Doc | undefined {
    if (table !== TABLE) return undefined;
    return {
      _id: id,
      _creationTime: 0,
      ...Object.fromEntries(this.#names.map((name) => [name, this.shape.items])),
    };
  }

  #open(): { store: Versions; deployment: Deployment } {
    const store = new Versions((table, _, id) => this.#outside(table, id));
    const deployment = new Deployment(store, TABLE, this.#names, this.shape.kind);
    return { store, deployment };
  }

  /** One call's run of the record holding `entries` in `ctx`'s transaction as `server/runs.ts`
   * makes it: its rows read before it runs, `handled` run where its handler runs, and its run's
   * one `fields.push`, whose folds the run writes into its rows (`server/carry.ts`). */
  async #carried(
    ctx: Ctx,
    deployment: Deployment,
    entries: readonly HeldField[],
    handled: () => void,
  ): Promise<void> {
    const run: Run = Reflect.construct(Run, [
      deployment.ctx(ctx, ctx.version),
      deployment.installation,
      { writer: WRITER, whole: false },
      undefined,
      [],
    ]);
    await run.read(entries);
    handled();
    run.add({
      counter: entries[0]?.counter ?? 0,
      seed: String(entries[0]?.counter ?? 0),
      wrote: [],
      held: entries.map((entry) => ({ ...entry, left: UNWRITTEN })),
    });
    await run.enter(await deployment.push(ctx, ctx.version, run.take()));
  }

  /** {@link Wide}: one record naming every field of each row, counted in the store. */
  async wide(stand: Stand): Promise<Wide> {
    const { store, deployment } = this.#open();
    const rowIds = Array.from({ length: this.rows }, (_, at) => Carry.#row(at));
    const seed = digest(this.shape.items);
    const held = (counter: number): HeldField[] =>
      rowIds.flatMap((rowId) =>
        this.#names.map((name) => ({
          table: TABLE,
          rowId,
          name,
          field: Lineage.ref(TABLE, rowId, name),
          counter,
          rows: [],
          pair: { seed },
        })),
      );
    const spent = (): Spent => ({ ...store.counted });
    const less = (after: Spent, before: Spent): Spent => ({
      ranges: after.ranges - before.ranges,
      gets: after.gets - before.gets,
    });
    const call = async (counter: number): Promise<Omit<Wide, "written">> =>
      await store.write(async (ctx) => {
        deployment.spent.clear();
        const began = spent();
        let checked = began;
        await this.#carried(ctx, deployment, held(counter), () => {
          checked = spent();
        });
        const log = deployment.spent.get(Deployment.PUSH) ?? { ranges: 0, gets: 0 };
        return {
          check: less(checked, began),
          log,
          hold: less(less(spent(), checked), log),
        };
      });
    await store.write(async (ctx) => {
      await ctx.db.insert("contracts", {
        wire: CURRENT_WIRE_CONTRACT_ID,
        status: { kind: "begun", epoch: "carry", first: true },
        secret: new Uint8Array(32).fill(7).buffer,
      });
    });
    if (stand === "started") {
      store.unlimited = true;
      await call(1).finally(() => {
        store.unlimited = false;
      });
    }
    const phases = await call(stand === "started" ? 2 : 1);
    const written: Record<string, number> = {};
    for (const { table } of store.footprint.writes) written[table] = (written[table] ?? 0) + 1;
    return { ...phases, written };
  }
}
