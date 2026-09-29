import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import type { FunctionReturnType } from "convex/server";
import { ConvexError, v } from "convex/values";
import { describe, expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Admission } from "../../src/component/merge/admission";
import { FieldEngine, rootKind } from "../../src/component/merge/engine";
import { Fields } from "../../src/component/merge/field";
import { Rows } from "../../src/component/merge/rows";
import { bytesHash } from "../../src/lib/hash";
import { Editor } from "../../src/merge/editor";
import { Frame } from "../../src/merge/frame";
import { hex, hostedActor, hostedWriter, unhex } from "../../src/merge/identity";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { component as componentApi, path, protocol, reference } from "../testkit/component";
import { Host, type Address, type MergeEffect } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { frame } from "../testkit/merge/requirement";
import { branded } from "../testkit/id";
import * as fn from "../testkit/registered";

vi.setConfig({ testTimeout: 300_000 });

/**
 * `ctx.db.field` in a mutation no device ran: its edits are authored by the component as one group
 * per field under the field epoch's hosted writer, in the mutation's transaction.
 */

type Kind = "count" | "set" | "text";
const KINDS = ["count", "set", "text"] as const;
const MEMBERS = ["x", "y", "z"] as const;

const fields: Record<Kind, Address> = {
  count: { table: "documents", rowId: "documents:job", field: "views" },
  set: { table: "documents", rowId: "documents:job", field: "tags" },
  text: { table: "documents", rowId: "documents:job", field: "title" },
};

type Edited = FunctionReturnType<typeof api.protocol.edit>;
type Step =
  | { kind: "count"; delta: number }
  | { kind: "set"; add: boolean; member: string }
  | { kind: "text"; at: "start" | "end"; text: string };
type Answer<T> = { ok: T } | { refused: string | undefined };

async function outcome<T>(run: Promise<T>): Promise<Answer<T>> {
  try {
    return { ok: await run };
  } catch (error) {
    if (!(error instanceof ConvexError)) {
      return { refused: error instanceof Error ? error.message : undefined };
    }
    const data: unknown = error.data;
    if (typeof data !== "object" || data === null) return { refused: undefined };
    const refusal = "refusal" in data ? data.refusal : "code" in data ? data.code : undefined;
    return { refused: typeof refusal === "string" ? refusal : undefined };
  }
}

/** The plan an editor builds for `step`, as `ctx.db.field` builds it in a handler. */
function plan(step: Step): string {
  const editor = new Editor(step.kind);
  if (step.kind === "count") editor.add({ delta: BigInt(step.delta) });
  else if (step.kind === "set") {
    if (step.add) editor.add({ value: step.member });
    else editor.retract({ value: step.member });
  } else editor.insert({ at: { type: step.at }, text: step.text });
  return editor.plan();
}

const request = (step: Step) => ({ ...fields[step.kind], kind: step.kind, plan: plan(step) });

/** What the fields hold: a count's sum, a set's members, a text's inserts at its two ends. */
class Model {
  count = 0;
  text = "";
  readonly members = new Set<string>();
  readonly hosted: Record<Kind, number> = { count: 0, set: 0, text: 0 };
  readonly groups: Record<Kind, number> = { count: 0, set: 0, text: 0 };

  apply(step: Step, hosted: boolean) {
    this.groups[step.kind] += 1;
    if (hosted) this.hosted[step.kind] += 1;
    if (step.kind === "count") this.count += step.delta;
    else if (step.kind === "set") {
      if (step.add) this.members.add(step.member);
      else this.members.delete(step.member);
    } else this.text = step.at === "start" ? step.text + this.text : this.text + step.text;
  }
}

class Run {
  readonly host = new Host();
  readonly model = new Model();
  devices = 0;

  constructor(readonly tc: hegel.TestCase) {}

  step(kind: Kind): Step {
    if (kind === "count")
      return { kind, delta: this.tc.draw(gs.integers({ minValue: -3, maxValue: 5 })) };
    if (kind === "set")
      return {
        kind,
        add: this.tc.draw(gs.booleans()),
        member: this.tc.draw(gs.sampledFrom(MEMBERS)),
      };
    return {
      kind,
      at: this.tc.draw(gs.sampledFrom(["start", "end"] as const)),
      text: this.tc.draw(gs.sampledFrom(["p", "qr"])),
    };
  }

  /** A hosted edit, or one inside a mutation that also writes a row and then throws. */
  async edit(step: Step, thrown: boolean): Promise<Answer<Edited>> {
    if (!thrown) return await outcome(this.host.convex.mutation(api.protocol.edit, request(step)));
    return await outcome(
      this.host.convex.run(async (ctx) => {
        await ctx.db.insert("blobs", {
          hash: "row",
          bytes: 0,
          chunks: 0,
          createdAt: 0,
          updatedAt: 0,
        });
        await ctx.runMutation(api.protocol.edit, request(step));
        throw new Error("rolled back");
      }),
    );
  }

  async job(kind: Kind, thrown: boolean) {
    const step = this.step(kind);
    const answer = await this.edit(step, thrown);
    if (thrown) {
      expect(answer).toEqual({ refused: "rolled back" });
      return;
    }
    if (!("ok" in answer)) throw new Error(`edit refused: ${answer.refused}`);
    expect(answer.ok.actorId).toBe(await hostedWriter(fields[kind], 0));
    expect(hostedActor(answer.ok.actorId)).toBe(answer.ok.actorId);
    expect(answer.ok.counter).toBe(String(this.model.hosted[kind]));
    this.model.apply(step, true);
  }

  /** A device group with an empty context, or one forged under the field's hosted writer. */
  async device(kind: "count" | "set", forged: boolean) {
    const step = this.step(kind);
    const intent =
      step.kind === "count"
        ? { op: "add" as const, delta: step.delta }
        : {
            op: step.kind === "set" && step.add ? ("add" as const) : ("delete" as const),
            value: step.kind === "set" ? step.member : "",
          };
    const operations = FieldEngine.stateless(kind, intent);
    if (!operations) throw new Error("not a stateless intent");
    this.devices += 1;
    const actor = forged
      ? unhex(await hostedWriter(fields[kind], 0))
      : unhex(`dd${this.devices.toString(16).padStart(30, "0")}`);
    const counter = forged ? BigInt(this.model.hosted[kind]) : 0n;
    const payload = frame(actor, counter, [], operations).bytes.slice().buffer;
    const effect: MergeEffect = {
      effectId: `device:${this.devices}`,
      actorId: hex(actor),
      ...fields[kind],
      kind,
      paged: false,
      payload,
      hash: await bytesHash(payload),
      intent,
    };
    const pushed = await outcome(this.host.push([effect]));
    if (forged) {
      expect(pushed).toEqual({ refused: "actorMismatch" });
      return;
    }
    expect(pushed).toMatchObject({ ok: { result: { outcome: "applied" } } });
    // A device's delete here names an empty context and covers nothing.
    if (step.kind === "set" && !step.add) this.model.groups.set += 1;
    else this.model.apply(step, false);
  }

  /**
   * Convex serializes two edits under OCC and convex-test runs them one at a time, so the race is
   * staged: edit B is authored against the snapshot edit A also reads, A commits, and B's stale
   * group then reaches placement: the same bytes as A's are A's group, any other is refused.
   */
  async stale(kind: Kind) {
    const exists = await this.host.convex.run(
      async (ctx) =>
        (await ctx.db
          .query("fields")
          .withIndex("by_table_and_rowid_and_field", (q) =>
            q
              .eq("table", fields[kind].table)
              .eq("rowId", fields[kind].rowId)
              .eq("field", fields[kind].field),
          )
          .unique()) !== null,
    );
    if (!exists) return;
    const derived = this.step(kind);
    let stale: ArrayBuffer | undefined;
    await outcome(
      this.host.convex.run(async (ctx) => {
        stale = (await ctx.runMutation(api.protocol.edit, request(derived))).update;
        throw new Error("rolled back");
      }),
    );
    if (stale === undefined) throw new Error("the stale edit authored nothing");
    const first = this.step(kind);
    const landed = await this.edit(first, false);
    if (!("ok" in landed)) throw new Error(`edit refused: ${landed.refused}`);
    this.model.apply(first, true);
    const bytes = stale;
    const judged = await this.host.convex.run(async (ctx) => {
      const field = await ctx.db.get(await this.host.fieldIdIn(ctx, fields[kind]));
      if (field === null) throw new Error("field missing");
      const frames = [Frame.decode(new Uint8Array(bytes))];
      return new Admission(
        await Rows.open(ctx, field, await new Fields(ctx).canonical(field), frames),
        rootKind(kind),
      ).judge(frames, new Set());
    });
    expect(judged).toEqual(
      hex(new Uint8Array(bytes)) === hex(new Uint8Array(landed.ok.update))
        ? { placed: [] }
        : { refused: "duplicateIdentity" },
    );
  }

  async check() {
    const held = await this.host.convex.run(async (ctx) => {
      const out: Partial<Record<Kind, { value: unknown; groups: string[] }>> = {};
      for (const kind of KINDS) {
        const at = fields[kind];
        const found = await ctx.db
          .query("fields")
          .withIndex("by_table_and_rowid_and_field", (q) =>
            q.eq("table", at.table).eq("rowId", at.rowId).eq("field", at.field),
          )
          .unique();
        if (found === null) continue;
        const groups = await ctx.db
          .query("groups")
          .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
            q.eq("fieldId", found._id).eq("epoch", 0),
          )
          .collect();
        out[kind] = {
          value: (await new Fields(ctx).fold(found)).engine.materialize(kind),
          groups: groups.map((row) => row.groupId),
        };
      }
      return { out, rows: (await ctx.db.query("blobs").collect()).length };
    });
    expect(held.rows).toBe(0);
    expect(Number(held.out.count?.value ?? 0)).toBe(this.model.count);
    expect(held.out.text?.value ?? "").toBe(this.model.text);
    const members = held.out.set?.value ?? [];
    expect(Array.isArray(members) ? new Set(members.map(String)) : members).toEqual(
      this.model.members,
    );
    for (const kind of KINDS) {
      const groups = held.out[kind]?.groups ?? [];
      expect(groups).toHaveLength(this.model.groups[kind]);
      const hosted = await hostedWriter(fields[kind], 0);
      expect(groups.filter((id) => id.startsWith(hosted))).toHaveLength(this.model.hosted[kind]);
    }
  }
}

describe("a hosted edit authors under the field's hosted writer", () => {
  test("under drawn edits, rollbacks, stale snapshots and device pushes, an edit authors only as its epoch's hosted writer, one group per edit at the writer's next counter, lands with its row writes or not at all, never forks its chain, and converges with device groups", async () => {
    await hegel.testAsync(async (tc) => {
      const run = new Run(tc);
      const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 12 }));
      for (let step = 0; step < steps; step += 1) {
        const kind = tc.draw(gs.sampledFrom(KINDS));
        const device = kind === "text" ? "count" : kind;
        switch (
          tc.draw(gs.sampledFrom(["job", "rollback", "device", "forged", "stale"] as const))
        ) {
          case "job":
            await run.job(kind, false);
            break;
          case "rollback":
            await run.job(kind, true);
            break;
          case "device":
            await run.device(device, false);
            break;
          case "forged":
            await run.device(device, true);
            break;
          case "stale":
            await run.stale(kind);
            break;
        }
        await run.check();
      }
    }, settings(200));
  }, 600_000);

  test.each([
    { kind: "count", delta: 1 },
    { kind: "set", add: true, member: "x" },
    { kind: "text", at: "end", text: "p" },
  ] satisfies Step[])(
    "a $kind edit reads what it names, flat within a log factor at 1x and 10x history",
    async (step) => {
      const edit = async (history: number) => {
        const host = new Host();
        for (let run = 0; run < history; run += 1) {
          await host.convex.mutation(api.protocol.edit, request(step));
        }
        await host.folds();
        const measured = await host.measure((ctx) =>
          ctx.runMutation(api.protocol.edit, request(step)),
        );
        return measured.cost;
      };
      const small = await edit(64);
      const large = await edit(640);
      expect(large.documentsRead).toBeLessThanOrEqual(small.documentsRead + 4);
      expect(large.bytesRead).toBeLessThanOrEqual(small.bytesRead + small.bytesRead / 4 + 4_096);
    },
  );

  test("an edit that names what only a device can author is refused unsupported", async () => {
    const host = new Host();
    const editor = new Editor("text");
    editor.insert({ at: { type: "start" }, text: "a" });
    await host.convex.mutation(api.protocol.edit, {
      ...fields.text,
      kind: "text",
      plan: editor.plan(),
    });
    const token = { bytes: new Uint8Array(8).buffer, key: "k" };
    const refused = [
      (edit: Editor) =>
        edit.insert({
          at: { type: "after", anchor: { operationId: token, scalarOffset: 0 } },
          text: "b",
        }),
      (edit: Editor) =>
        edit.retract({ scalars: [{ operationId: token, scalarOffset: 0, count: 1 }] }),
      (edit: Editor) => {
        const written = edit.insert({ at: { type: "start" }, text: "b" });
        edit.insert({
          at: { type: "before", anchor: { operationId: written.id, scalarOffset: 0 } },
          text: "c",
        });
      },
    ];
    for (const build of refused) {
      const edit = new Editor("text");
      build(edit);
      expect(
        await outcome(
          host.convex.mutation(api.protocol.edit, {
            ...fields.text,
            kind: "text",
            plan: edit.plan(),
          }),
        ),
      ).toEqual({ refused: "EMBEDDED_UNSUPPORTED" });
    }
  });
});

const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    owner: v.string(),
    views: e.count(),
    tags: e.set(v.string()),
    title: e.text(),
  }),
});
const component = componentApi({
  protocol: { edit: protocol("edit"), materialize: protocol("materialize") },
  rows: { changed: reference("components/embedded/rows:changed") },
});
const jobRow = branded("documents", "documents:job");
const row = { _id: "documents:job", _creationTime: 1, owner: "o", views: 0, tags: [], title: "" };

/** A job's context: an internal mutation whose component calls land on the real component. */
function jobCtx(host: Host) {
  return {
    auth: { getUserIdentity: async () => null },
    db: {
      get: async (_table: string, id?: string) => ((id ?? _table) === row._id ? row : null),
      normalizeId: (table: string, id: string) => (id.startsWith(`${table}:`) ? id : null),
    },
    meta: {
      getFunctionMetadata: async () => ({
        name: "jobs:tally",
        componentPath: "",
        type: "mutation" as const,
        visibility: "internal" as const,
      }),
      getRequestMetadata: async () => ({ requestId: "request-1" }),
    },
    runQuery: async (reference: unknown, args: never) =>
      path(reference)?.endsWith("materialize")
        ? await host.convex.query(api.protocol.materialize, args)
        : [],
    runMutation: async (reference: unknown, args: never) => {
      if (path(reference)?.endsWith("rows:changed")) return null;
      if (!path(reference)?.endsWith("edit")) throw new Error(`unexpected ${path(reference)}`);
      return await host.convex.mutation(api.protocol.edit, args);
    },
  };
}

describe("ctx.db.field in a mutation no device ran", () => {
  const embedded = defineEmbedded({ component, schema });
  const tally = embedded.replicated.internalMutation({
    args: { fail: v.boolean() },
    handler: async (ctx, { fail }) => {
      ctx.db.field("documents", jobRow, "views").add({ delta: 2n });
      const title = ctx.db.field("documents", jobRow, "title");
      const hello = title.insert({ at: { type: "end" }, text: "hello" });
      title.insert({
        at: { type: "after", anchor: { operationId: hello.id, scalarOffset: 4 } },
        text: "!",
      });
      if (fail) throw new Error("refused by the job");
      return null;
    },
  });

  test("authors each field's edits as one group under its hosted writer", async () => {
    const host = new Host();
    await fn.invoke(tally, jobCtx(host), { fail: false });
    await fn.invoke(tally, jobCtx(host), { fail: false });
    const held = await host.convex.run(async (ctx) => {
      const out: Record<string, { value: unknown; groups: string[] }> = {};
      for (const at of [fields.count, fields.text]) {
        const field = await ctx.db.get(await host.fieldIdIn(ctx, at));
        if (field === null) throw new Error("field missing");
        const groups = await ctx.db
          .query("groups")
          .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
            q.eq("fieldId", field._id).eq("epoch", 0),
          )
          .collect();
        out[at.field] = {
          value: (await new Fields(ctx).fold(field)).engine.materialize(field.kind),
          groups: groups.map((group) => group.groupId),
        };
      }
      return out;
    });
    expect(Number(held.views?.value)).toBe(4);
    expect(held.title?.value).toBe("hello!hello!");
    for (const at of [fields.count, fields.text]) {
      const hosted = await hostedWriter(at, 0);
      expect(held[at.field]?.groups.every((id) => id.startsWith(hosted))).toBe(true);
      expect(held[at.field]?.groups).toHaveLength(2);
    }
  });

  test("a job that throws after its edits authors nothing", async () => {
    const host = new Host();
    await expect(fn.invoke(tally, jobCtx(host), { fail: true })).rejects.toThrow(
      "refused by the job",
    );
    const fieldsHeld = await host.convex.run(
      async (ctx) => (await ctx.db.query("fields").collect()).length,
    );
    expect(fieldsHeld).toBe(0);
  });
});
