/**
 * {@link Removed}: a held field's presence is its row's key, on the deployment's side. A hosted
 * run (`server/mutation.ts`, its writes taken by `server/capture.ts`) removes, empties and writes
 * again a held text and then a held map, and replaces its row without them; each step checks the
 * stored row's key. Each kind runs twice: unstarted, where the component's hosted write answers
 * none and the run renders the value itself (`Mutation.hold`), and started, where it logs a row
 * and wakes the row's settle, run here by `server/settle.ts`'s fold (`shows`). The
 * component's `chunks` calls are a stand-in holding the field's value, the one fact the server's
 * code reads off them. Last, a removal and an empty write run one after the other on a started
 * field before its settle: the later to commit decides, as plain Convex's last writer does.
 */
import { componentsGeneric } from "convex/server";
import { v, type Value } from "convex/values";

import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { e } from "../../src/values";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Limit } from "../../src/lib/limit";
import { TableNumber } from "../../src/lib/table";
import { emptyValue } from "../../src/sequence/schema";
import { equalValues } from "../../src/sequence/values";
import { Computed } from "../../src/server/computed";
import { Declared } from "../../src/server/declared";
import { encodeAnalysis } from "../../src/schema/analysis";
import { Installation } from "../../src/server/installation";
import { Mutation } from "../../src/server/mutation";
import { Settle } from "../../src/server/settle";
import type { Removed } from "../../../../docs/spec/fields/log.yaml";

const NUMBER = 10_002;
const ID = TableNumber.encode(NUMBER, new Uint8Array(16).fill(7));

type Row = Record<string, unknown>;
type Write = (row: Row) => { patch: Row } | { replace: Row };

interface Kind {
  readonly name: "body" | "tags";
  readonly value: Value;
  readonly empty: Value;
}

const KINDS: readonly Kind[] = [
  { name: "body", value: "abc", empty: "" },
  { name: "tags", value: { a: "1" }, empty: {} },
];

const shown = (row: Row, name: string): string =>
  Object.hasOwn(row, name) ? JSON.stringify(row[name]) : "absent";

const nameOf = (reference: unknown): string => {
  const path: unknown = Reflect.get(Object(reference), Symbol.for("toReferencePath"));
  if (typeof path === "string") return path;
  const name: unknown = Reflect.get(Object(reference), Symbol.for("functionName"));
  return typeof name === "string" ? name : "";
};

const handle = async (registered: unknown, ctx: unknown, args: unknown): Promise<unknown> =>
  await Reflect.apply(Reflect.get(Object(registered), "_handler"), registered, [ctx, args]);

export class PresenceCheck {
  static readonly #schema = defineEmbeddedSchema({
    notes: replicatedTable({
      title: v.string(),
      body: v.optional(e.text()),
      tags: v.optional(e.object(v.object({ a: v.optional(v.string()) }))),
    }),
  });
  readonly #installation = new Installation({
    component: componentsGeneric().embedded as never,
    schema: new Computed(PresenceCheck.#schema),
  });
  #row: Row = { _id: ID, _creationTime: 1, title: "t" };
  readonly #kinds = this.#installation.kinds.get("notes") ?? new Map();
  /** The component's held value of each field, once started; none while unstarted. */
  readonly #held = new Map<string, Value>();
  #started = false;
  /** The settles the runs woke, each its row's wake. */
  readonly #wakes = new Map<string, unknown>();
  #jobs = 0;
  /** The fields holding a logged row no fold has passed, each by its name. */
  readonly #unfolded = new Map<string, string>();
  #logged = 0;
  #folded = 0;

  constructor(private readonly kind: Kind) {}

  #ctx(): object {
    const row = (): Row => this.#row;
    return {
      db: {
        normalizeId: (table: string, id: string) =>
          table === "notes" && TableNumber.decode(id) === NUMBER ? id : null,
        get: async () => ({ ...row() }),
        patch: async (...args: unknown[]) => {
          const fields = args[args.length - 1];
          if (typeof fields !== "object" || fields === null)
            throw new EmbeddedInvariantError("presence: a patch of no fields");
          const next: Row = { ...row() };
          for (const [key, value] of Object.entries(fields))
            if (value === undefined) delete next[key];
            else next[key] = value;
          this.#row = next;
        },
        replace: async (...args: unknown[]) => {
          const fields = args[args.length - 1];
          if (typeof fields !== "object" || fields === null)
            throw new EmbeddedInvariantError("presence: a replace of no fields");
          const next: Row = { _id: ID, _creationTime: 1 };
          for (const [key, value] of Object.entries(fields))
            if (value !== undefined) next[key] = value;
          this.#row = next;
        },
        query: () => {
          throw new EmbeddedInvariantError("presence: a run queries nothing");
        },
        system: { normalizeId: () => null, get: async () => null },
      },
      meta: {
        getTransactionMetrics: async () =>
          Object.fromEntries(Limit.METRICS.map((metric) => [metric, { used: 0, remaining: 1e12 }])),
        getSnapshotTs: () => 1n,
        getFunctionMetadata: async () => ({ name: "notes:edit", visibility: "public" }),
        getRequestMetadata: async () => ({
          requestId: "presence",
          ip: null,
          userAgent: null,
          scheduledFunctionId: "job",
        }),
      },
      auth: { getUserIdentity: async () => null },
      runQuery: async (reference: unknown, args: unknown) => {
        if (nameOf(reference).endsWith("/chunks/hostedView")) {
          const fields: unknown = Reflect.get(Object(args), "fields");
          return Array.isArray(fields) ? fields.map(() => ({ counter: 0 })) : [];
        }
        if (nameOf(reference).endsWith("_settle:driving"))
          return { exit: false, term: this.#folded, row: { ...this.#row } };
        throw new EmbeddedInvariantError(`presence: a query of ${nameOf(reference)}`);
      },
      runMutation: async (reference: unknown, args: unknown) => {
        const name = nameOf(reference);
        const field = String(Reflect.get(Object(args), "field"));
        if (name.endsWith("/chunks/hosted")) {
          if (!this.#started) return null;
          const written: Value = Reflect.get(Object(args), "written");
          const name = String(Reflect.get(Object(args), "name"));
          const before: Value = this.#held.has(field)
            ? (this.#held.get(field) ?? null)
            : name === this.kind.name
              ? this.kind.value
              : (emptyValue(this.#kinds.get(name) ?? { kind: "text" }) ?? null);
          if (equalValues(written, before)) return "unchanged";
          this.#held.set(field, written);
          this.#unfolded.set(field, name);
          this.#logged += 1;
          return `chunkRows:${this.#logged}`;
        }
        if (name.endsWith("/fields/fold")) {
          const held = [...this.#unfolded].map(([field, name]) => {
            this.#folded += 1;
            return {
              field,
              name,
              shown: true,
              version: { counter: this.#folded, nonce: "0".repeat(16) },
              value: this.#held.get(field) ?? null,
            };
          });
          this.#unfolded.clear();
          return { fields: [], held, rows: held.length, more: false, term: this.#folded + 1 };
        }
        if (name.endsWith("/fields/rendered")) return null;
        if (name.endsWith("/fields/hosted")) {
          const writes: unknown = Reflect.get(Object(args), "writes");
          if (Array.isArray(writes) && writes.length > 0)
            throw new EmbeddedInvariantError(
              "presence: a held field's write reached the field log",
            );
          return { logged: [], named: [], woken: [] };
        }
        throw new EmbeddedInvariantError(`presence: a call of ${name}`);
      },
      scheduler: {
        runAfter: async (_delay: number, _reference: unknown, args: unknown) => {
          this.#jobs += 1;
          this.#wakes.set(`job:${this.#jobs}`, args);
          return `job:${this.#jobs}`;
        },
        cancel: async (job: string) => void this.#wakes.delete(job),
      },
    };
  }

  /** A hosted run of `write` over the row. */
  async run(write: Write): Promise<void> {
    const mutation = new Mutation(
      this.#installation,
      async (ctx) => {
        const id = ctx.db.normalizeId("notes", ID);
        if (id === null) throw new EmbeddedInvariantError("presence: no note");
        const held = await ctx.db.get(id);
        if (held === null) throw new EmbeddedInvariantError("presence: the note is gone");
        const wrote = write(held);
        if ("patch" in wrote) await ctx.db.patch(id, wrote.patch as never);
        else await ctx.db.replace(id, wrote.replace as never);
        return null;
      },
      new Declared({}, undefined),
    );
    const stubs: object = { ctx: this.#ctx() };
    await mutation.run(Reflect.get(stubs, "ctx"), {});
  }

  /** Every settle the runs woke, each by `server/settle.ts`'s fold. */
  async settle(): Promise<void> {
    const settle = new Settle({
      component: componentsGeneric().embedded as never,
      analysis: encodeAnalysis(PresenceCheck.#schema.analysis),
    });
    for (const [job, wake] of this.#wakes) {
      this.#wakes.delete(job);
      await handle(settle.fold, this.#ctx(), wake);
    }
  }

  /** The field's key on the stored row: `absent`, or its value. */
  get key(): string {
    return shown(this.#row, this.kind.name);
  }

  /** The field started with the row's value, which the component holds from then on, every
   * other held field its kind's empty value. */
  start(): void {
    this.#started = true;
  }

  static async run(): Promise<boolean> {
    let held = true;
    for (const kind of KINDS)
      for (const started of [false, true]) {
        const check = new PresenceCheck(kind);
        await check.run(() => ({ patch: { [kind.name]: kind.value } }));
        if (started) check.start();
        const steps: [string, Write, string][] = [
          ["removed", () => ({ patch: { [kind.name]: undefined } }), "absent"],
          ["removed again", () => ({ patch: { [kind.name]: undefined } }), "absent"],
          [
            "written empty",
            () => ({ patch: { [kind.name]: kind.empty } }),
            JSON.stringify(kind.empty),
          ],
          [
            "written again",
            () => ({ patch: { [kind.name]: kind.value } }),
            JSON.stringify(kind.value),
          ],
          [
            "replaced without it",
            ({ _id, _creationTime, [kind.name]: _gone, ...rest }) => ({ replace: rest }),
            "absent",
          ],
          [
            "written empty",
            () => ({ patch: { [kind.name]: kind.empty } }),
            JSON.stringify(kind.empty),
          ],
          ["removed", () => ({ patch: { [kind.name]: undefined } }), "absent"],
        ];
        const said: string[] = [];
        let exact = true;
        for (const [what, write, want] of steps) {
          await check.run(write);
          const ran = check.key;
          await check.settle();
          const settled = check.key;
          said.push(`${what} ${ran}, settled ${settled}`);
          exact &&= settled === want && (ran === want || started);
        }
        const last = new PresenceCheck(kind);
        await last.run(() => ({ patch: { [kind.name]: kind.value } }));
        if (started) last.start();
        await last.run(() => ({ patch: { [kind.name]: undefined } }));
        await last.run(() => ({ patch: { [kind.name]: kind.empty } }));
        await last.settle();
        const emptied = last.key;
        await last.run(() => ({ patch: { [kind.name]: kind.empty } }));
        await last.run(() => ({ patch: { [kind.name]: undefined } }));
        await last.settle();
        const removed = last.key;
        exact &&= emptied === JSON.stringify(kind.empty) && removed === "absent";
        said.push(`removal then empty write ${emptied}, empty write then removal ${removed}`);
        held &&= exact;
        process.stdout.write(
          `presence: ${kind.name} ${started ? "started" : "unstarted"} (${check.#logged} rows logged, ${check.#folded} folds): ${said.join("; ")}: ${exact ? "exact" : "MISAPPLIED: a row's key is not what Removed says"}\n`,
        );
      }
    return held;
  }
}
