import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import type { GenericMutationCtx } from "convex/server";
import { ConvexError, v } from "convex/values";
import { describe, expect, test, vi } from "vitest";

import type { DataModel } from "../../src/component/_generated/dataModel";
import { Admission } from "../../src/component/merge/admission";
import { groupId, rootKind } from "../../src/component/merge/engine";
import { Fields } from "../../src/component/merge/field";
import { Rows } from "../../src/component/merge/rows";
import { bytesHash } from "../../src/lib/hash";
import { Frame } from "../../src/merge/frame";
import { hex, hostedActor, hostedWriter, unhex } from "../../src/merge/identity";
import type { AuthoredOperation } from "../../src/merge/operation";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { Host, type Address, type MergeEffect } from "../testkit/hosted";
import { branded } from "../testkit/id";
import { Job, jobComponent } from "../testkit/job";
import { settings } from "../testkit/merge/history";
import { frame } from "../testkit/merge/requirement";
import * as fn from "../testkit/registered";
import { Typist, grow } from "../testkit/typist";

vi.setConfig({ testTimeout: 300_000 });

type Kind = "count" | "set" | "text";

const KINDS = ["count", "set", "text"] as const;
const MEMBERS = ["x", "y", "z"] as const;

const fields: Record<Kind, Address> = {
  count: { table: "documents", rowId: "documents:job", field: "views" },
  set: { table: "documents", rowId: "documents:job", field: "tags" },
  text: { table: "documents", rowId: "documents:job", field: "title" },
};

type Step =
  | { kind: "count"; delta: number }
  | { kind: "set"; add: boolean; member: string }
  | { kind: "text"; index: number; remove: number; insert: string };

type Answer<T> = { ok: T } | { refused: string | undefined };

const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    owner: v.string(),
    views: e.count(),
    tags: e.set(v.string()),
    title: e.text(),
  }),
});
const embedded = defineEmbedded({ component: jobComponent, schema });
const jobRow = branded("documents", "documents:job");
const row = { _id: "documents:job", _creationTime: 1, owner: "o", views: 0, tags: [], title: "" };

/**
 * The job the laws drive: it reads the row and patches one field as `step` says, and answers
 * whether that changed the field; `forge` also writes a count that is not an integer, which the
 * deployment refuses after this field's group was authored, rolling back every edit and row write
 * of the mutation.
 */
const job = embedded.replicated.internalMutation({
  args: { step: v.any(), forge: v.boolean() },
  handler: async (ctx, args: { step: Step; forge: boolean }) => {
    const { step } = args;
    const read = await ctx.db.get(jobRow);
    if (read === null) throw new Error("missing");
    if (step.kind === "count") {
      await ctx.db.patch(jobRow, { views: read.views + step.delta });
    } else if (step.kind === "set") {
      const tags = new Set(read.tags);
      if (step.add) tags.add(step.member);
      else tags.delete(step.member);
      await ctx.db.patch(jobRow, { tags: [...tags] });
    } else {
      const title = Array.from(read.title);
      title.splice(step.index, step.remove, ...Array.from(step.insert));
      await ctx.db.patch(jobRow, { title: title.join("") });
    }
    if (args.forge) await ctx.db.patch(jobRow, { views: read.views + 0.5 });
    return null;
  },
});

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

const invoked = async (ctx: GenericMutationCtx<DataModel>, step: Step, forge = false) =>
  await fn.invoke(job, new Job(ctx, [row]).context, { step, forge });

/**
 * What the fields must hold after every step: a count is the sum of every add that landed; a set
 * member is present once an add of it landed after every job retraction of it, since a job's
 * retraction covers what the field held and a device group here names an empty context; a text is
 * its splices applied in order.
 */
class Model {
  count = 0;
  text = "";
  readonly members = new Set<string>();
  readonly counters: Record<Kind, number> = { count: 0, set: 0, text: 0 };
  readonly groups: Record<Kind, number> = { count: 0, set: 0, text: 0 };

  /** Whether a job's `step` changes what the field renders: a write that does not authors nothing. */
  changes(step: Step): boolean {
    if (step.kind === "count") return step.delta !== 0;
    if (step.kind === "set") return this.members.has(step.member) !== step.add;
    return this.text.slice(step.index, step.index + step.remove) !== step.insert;
  }

  apply(step: Step, hosted: boolean) {
    this.groups[step.kind] += 1;
    if (hosted) this.counters[step.kind] += 1;
    if (step.kind === "text") {
      this.text =
        this.text.slice(0, step.index) + step.insert + this.text.slice(step.index + step.remove);
    } else if (step.kind === "count") {
      this.count += step.delta;
    } else if (step.add) {
      this.members.add(step.member);
    } else if (hosted) {
      this.members.delete(step.member);
    }
  }
}

class Run {
  readonly host = new Host();
  readonly model = new Model();
  readonly hosted: Record<Kind, string>;
  devices = 0;

  private constructor(
    readonly tc: hegel.TestCase,
    hosted: Record<Kind, string>,
  ) {
    this.hosted = hosted;
  }

  static async open(tc: hegel.TestCase) {
    return new Run(tc, {
      count: await hostedWriter(fields.count, 0),
      set: await hostedWriter(fields.set, 0),
      text: await hostedWriter(fields.text, 0),
    });
  }

  step(kind: Kind): Step {
    if (kind === "count") {
      return { kind, delta: this.tc.draw(gs.integers({ minValue: -3, maxValue: 5 })) };
    }
    if (kind === "set") {
      return {
        kind,
        add: this.tc.draw(gs.booleans()),
        member: this.tc.draw(gs.sampledFrom(MEMBERS)),
      };
    }
    const length = this.model.text.length;
    const index = this.tc.draw(gs.integers({ minValue: 0, maxValue: length }));
    return {
      kind,
      index,
      remove: this.tc.draw(gs.integers({ minValue: 0, maxValue: length - index })),
      insert: this.tc.draw(gs.sampledFrom(["", "p", "qr"])),
    };
  }

  /**
   * A job, or one that also writes a row and names a forged identity, so the component refuses
   * it after this field's edit was authored: the whole mutation rolls back.
   */
  async job(step: Step, forged: boolean) {
    const answer = await outcome(
      this.host.convex.run(async (ctx) => {
        if (forged) {
          await ctx.db.insert("blobs", {
            hash: "row",
            bytes: 0,
            chunks: 0,
            createdAt: 0,
            updatedAt: 0,
          });
        }
        return await invoked(ctx, step, forged);
      }),
    );
    if (forged) {
      expect(answer).toEqual({ refused: "EMBEDDED_INVALID_ARGUMENT" });
      return;
    }
    if (!("ok" in answer)) throw new Error(`job refused: ${answer.refused}`);
    if (!this.model.changes(step)) return;
    const hosted = this.hosted[step.kind];
    expect(hostedActor(hosted)).toBe(hosted);
    const latest = await this.host.convex.run((ctx) => this.#latest(ctx, step.kind));
    if (latest === undefined) throw new Error("a job's write authored no group");
    const authored = Frame.decode(new Uint8Array(latest));
    expect(authored.epoch).toBe(0n);
    expect(hex(authored.groupId)).toBe(
      hex(groupId(unhex(hosted), BigInt(this.model.counters[step.kind]))),
    );
    this.model.apply(step, true);
  }

  /** A device group with an empty context, or one forged under the field's hosted writer. */
  async device(kind: "count" | "set", forged: boolean) {
    const step = this.step(kind);
    const operations: AuthoredOperation[] =
      step.kind === "count"
        ? [{ type: "countAdd", address: null, delta: BigInt(step.delta) }]
        : step.kind === "set"
          ? [
              {
                type: step.add ? "setAdd" : "setRetract",
                address: null,
                value: { kind: "string", value: step.member },
              },
            ]
          : [];
    this.devices += 1;
    const actor = forged
      ? unhex(this.hosted[kind])
      : unhex(`dd${this.devices.toString(16).padStart(30, "0")}`);
    const counter = forged ? BigInt(this.model.counters[kind]) : 0n;
    const payload = frame(actor, counter, [], operations).bytes.slice().buffer;
    const hash = await bytesHash(payload);
    const effect: MergeEffect = {
      effectId: `device:${this.devices}`,
      actorId: hex(actor),
      ...fields[kind],
      kind,
      payload,
      hash,
      intent: { op: "merge", updateHash: hash },
    };
    const pushed = await outcome(this.host.push([effect]));
    if (forged) {
      expect(pushed).toEqual({ refused: "actorMismatch" });
      return;
    }
    expect(pushed).toMatchObject({ ok: { result: { outcome: "applied" } } });
    this.model.apply(step, false);
  }

  /**
   * Convex serializes two jobs under OCC and convex-test runs them one at a time, so the race is
   * staged: job B authors its group on the snapshot job A also reads and rolls back, A commits,
   * and B's stale group then reaches placement: the same bytes as A's are A's group, any other is
   * refused.
   */
  async stale(kind: Kind) {
    const derived = this.step(kind);
    if (!this.model.changes(derived)) return;
    let stale: ArrayBuffer | undefined;
    await outcome(
      this.host.convex.run(async (ctx) => {
        await invoked(ctx, derived);
        stale = await this.#latest(ctx, kind);
        throw new Error("rolled back");
      }),
    );
    if (stale === undefined) throw new Error("the stale job authored nothing");
    const bytes = stale;
    const first = this.step(kind);
    if (!this.model.changes(first)) return;
    await this.job(first, false);
    const landed = await this.host.convex.run((ctx) => this.#latest(ctx, kind));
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
      hex(new Uint8Array(bytes)) === hex(new Uint8Array(landed ?? new ArrayBuffer(0)))
        ? { placed: [] }
        : { refused: "duplicateIdentity" },
    );
  }

  async #latest(ctx: GenericMutationCtx<DataModel>, kind: Kind) {
    const effect = await ctx.db
      .query("effects")
      .withIndex("by_actorid", (q) => q.eq("actorId", this.hosted[kind]))
      .order("desc")
      .first();
    return effect?.bytes;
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
          groups: groups.map((group) => group.groupId),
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
      expect(new Set(groups).size).toBe(groups.length);
      expect(groups.filter((id) => id.startsWith(this.hosted[kind]))).toHaveLength(
        this.model.counters[kind],
      );
    }
  }
}

describe("a mutation no device ran edits as the field's hosted writer", () => {
  test("under drawn jobs, refusals, stale snapshots and device pushes, a job's patch authors only as its epoch's hosted writer, one group per changed field at the writer's next counter, lands with its row writes or not at all, spends no counter on a refusal or an unchanged value, never forks its chain, and converges with device groups", async () => {
    await hegel.testAsync(async (tc) => {
      const run = await Run.open(tc);
      const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 12 }));
      for (let step = 0; step < steps; step += 1) {
        const kind = tc.draw(gs.sampledFrom(KINDS));
        const device = kind === "text" ? "count" : kind;
        switch (tc.draw(gs.sampledFrom(["job", "refused", "device", "forged", "stale"] as const))) {
          case "job":
            await run.job(run.step(kind), false);
            break;
          case "refused":
            await run.job(run.step(kind), true);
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
    }, settings(300));
  }, 600_000);

  test.each([
    ["count", { kind: "count", delta: 1 }],
    ["set", { kind: "set", add: true, member: "tag" }],
  ] as const)(
    "a %s job patches from the checkpoint's clock and the tail, in reads flat at 1x and 10x history",
    async (kind, step) => {
      const measured = async (history: number) => {
        const host = new Host();
        for (let run = 0; run < history; run += 1) {
          await host.convex.run((ctx) =>
            invoked(
              ctx,
              step.kind === "set"
                ? { kind: "set", add: run % 2 === 0, member: "tag" }
                : { kind: "count", delta: 1 },
            ),
          );
        }
        await host.folds();
        const authored = await host.measure((ctx) => invoked(ctx, step));
        return authored.cost;
      };
      const small = await measured(64);
      const large = await measured(640);
      console.log(JSON.stringify({ kind, small, large }));
      expect(large.documentsRead).toBeLessThanOrEqual(small.documentsRead + 4);
      expect(large.bytesRead).toBeLessThanOrEqual(small.bytesRead + small.bytesRead / 4 + 4_096);
    },
  );

  // A patch reads the whole value it writes, so its reads grow with the text, never faster: ten
  // times the history and the text read at most ten times the documents and bytes.
  test("a job's patch of a text reads linear in the text, never in its history", async () => {
    const measured = async (history: number) => {
      const host = new Host();
      const typist = new Typist(fields.text);
      // Past the last fold due, 24 groups stay in the unfolded tail at both sizes.
      await grow(host, typist, history + 24);
      const step = {
        kind: "text",
        index: Math.floor(typist.length / 2),
        remove: 2,
        insert: "yz",
      } as const;
      const authored = await host.measure((ctx) => invoked(ctx, step));
      const text = "a".repeat(typist.length);
      const value = await host.convex.run(async (ctx) => {
        const field = await ctx.db.get(await host.fieldIdIn(ctx, fields.text));
        if (field === null) throw new Error("field missing");
        return (await new Fields(ctx).fold(field)).engine.materialize("text");
      });
      expect(value).toBe(`${text.slice(0, step.index)}yz${text.slice(step.index + 2)}`);
      return authored.cost;
    };
    const small = await measured(480);
    const large = await measured(4_800);
    console.log(JSON.stringify({ kind: "text", small, large }));
    expect(large.documentsRead).toBeLessThanOrEqual(small.documentsRead * 10);
    expect(large.bytesRead).toBeLessThanOrEqual(small.bytesRead * 10);
  });
});
