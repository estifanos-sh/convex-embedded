/**
 * {@link Spelled}: one shared run (`Runs.run`) of `r` and `10r` records of one replicated
 * mutation whose argument is a `v.id("_storage")`, each naming a hosted file and patching a row
 * with it, as the `files` check's rows do, over a model of the run's transaction whose
 * `db.normalizeId` refuses a system table as Convex's does
 * (`convex/src/server/impl/database_impl.ts`, 1.51.0). Every record applies; counts the
 * `db.system.normalizeId` calls the run makes a record.
 */
import { componentsGeneric } from "convex/server";
import { v } from "convex/values";

import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Limit } from "../../src/lib/limit";
import { TableNumber } from "../../src/lib/table";
import { Computed } from "../../src/server/computed";
import { Installation } from "../../src/server/installation";
import { Declared } from "../../src/server/declared";
import { Mutation } from "../../src/server/mutation";
import { Replays } from "../../src/server/replays";
import { Runs } from "../../src/server/runs";
import type { Step, Stepped } from "../../src/server/batch";
import { carried, stepOf } from "./steps";
import type { Spelled } from "../../../../docs/spec/storage/ids.md";

const NUMBER = 10_001;
const STORAGE = 7;
const NAME = "attachments:attach";

type Counted = { applied: number; refused: string | undefined; asked: number };

export class AttachedCost {
  static async run(records: number): Promise<Counted> {
    const installation = new Installation({
      component: componentsGeneric().embedded as never,
      schema: new Computed(
        defineEmbeddedSchema({
          attachments: replicatedTable({ file: v.optional(v.id("_storage")) }),
        }),
      ),
    });
    const id = TableNumber.encode(NUMBER, new Uint8Array(16).fill(1));
    const files = Array.from({ length: records }, (_, at) =>
      TableNumber.encode(STORAGE, new Uint8Array(16).fill((at % 250) + 2)),
    );
    let row: Record<string, unknown> = { _id: id, _creationTime: 1 };
    let applied = 0;
    let asked = 0;
    const mutation = new Mutation(
      installation,
      async (ctx, { file }) => {
        if (typeof file !== "string") throw new EmbeddedInvariantError("attached: a file no id");
        const held = ctx.db.normalizeId("attachments", id);
        if (held === null) throw new EmbeddedInvariantError("attached: the row's id is no row's");
        await ctx.db.patch("attachments", held, { file });
        applied += 1;
        return null;
      },
      new Declared({ file: v.id("_storage") }, undefined),
    );
    const ctx = {
      db: {
        normalizeId: (table: string, held: string) => {
          if (table.startsWith("_"))
            throw new EmbeddedInvariantError(
              "System tables can only be accessed from db.system.normalizeId().",
            );
          return table === "attachments" && TableNumber.decode(held) === NUMBER ? held : null;
        },
        get: async () => row,
        patch: async (_: string, __: string, fields: Record<string, unknown>) => {
          row = { ...row, ...fields };
        },
        query: () => {
          throw new EmbeddedInvariantError("attached: a run's record queries nothing");
        },
        system: {
          normalizeId: (table: string, held: string) => {
            asked += 1;
            return table === "_storage" && TableNumber.decode(held) === STORAGE ? held : null;
          },
          get: async () => null,
        },
      },
      meta: {
        getTransactionMetrics: async () =>
          Object.fromEntries(Limit.METRICS.map((metric) => [metric, { used: 0, remaining: 1e12 }])),
        getSnapshotTs: () => 1n,
        getFunctionMetadata: async () => ({ name: NAME, visibility: "public" }),
        getRequestMetadata: async () => ({ requestId: "attached", ip: null, userAgent: null }),
      },
      runQuery: async () => {
        throw new EmbeddedInvariantError("attached: a run's record queries nothing");
      },
      runMutation: async (_: unknown, { records: pushed }: { records: unknown[] }) => ({
        records: pushed.map((_record, at) => ({
          outcome: "merge",
          readyThrough: at,
          rendered: [],
          tails: [],
          born: [],
          admission: null,
        })),
      }),
      scheduler: {},
    };
    const stubs: object = { ctx };
    const runs = new Runs(
      Reflect.get(stubs, "ctx"),
      new Map([[NAME, new Replays(mutation, true)]]),
    );
    const numbers = [{ table: "attachments", number: NUMBER }];
    let before: { step: Step; stepped: Stepped } | undefined;
    let refused: string | undefined;
    for (const [at, file] of files.entries()) {
      const own = { ...stepOf(NAME, { file }, at + 1), numbers };
      const step = before === undefined ? own : carried(own, before.step, before.stepped);
      try {
        before = { step, stepped: await runs.run(step) };
      } catch (error) {
        refused = `record ${at} refused ${error instanceof Error ? error.message : String(error)}`;
        break;
      }
    }
    return { applied, refused, asked: asked / records };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const r = 16;
    const [at, atM] = [await AttachedCost.run(r), await AttachedCost.run(10 * r)];
    const pass =
      at.applied === r &&
      atM.applied === 10 * r &&
      at.refused === undefined &&
      atM.refused === undefined &&
      atM.asked * 10 * r <= Math.max(1, at.asked * r);
    return {
      lines: [
        `gate ${JSON.stringify({ item: "F1", gate: "run attached (TS)", unit: "records of r naming a hosted _storage id that apply, and db.system.normalizeId calls a record", n: r, m: 10 * r, at: at.applied, atM: atM.applied, applied: [at.applied, atM.applied], refused: at.refused ?? atM.refused ?? null, asked: [at.asked, atM.asked], bound: "every record applies; the run asks once", pass })}`,
      ],
      flat: pass,
    };
  }
}
