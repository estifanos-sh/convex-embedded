import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import type { FunctionReturnType } from "convex/server";
import { ConvexError } from "convex/values";
import { describe, expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import type { Doc } from "../../src/component/_generated/dataModel";
import { Admission } from "../../src/component/merge/admission";
import { FieldEngine, rootKind } from "../../src/component/merge/engine";
import { Fields } from "../../src/component/merge/field";
import { Rows } from "../../src/component/merge/rows";
import { bytesHash } from "../../src/lib/hash";
import { Frame } from "../../src/merge/frame";
import { hex, hostedActor, hostedWriter, unhex } from "../../src/merge/identity";
import { Host, type Address, type MergeEffect } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { frame } from "../testkit/merge/requirement";
import { Typist, grow } from "../testkit/typist";

vi.setConfig({ testTimeout: 300_000 });

type Kind = "count" | "set" | "text";

const KINDS = ["count", "set", "text"] as const;

const fields: Record<Kind, Address> = {
  count: { table: "documents", rowId: "documents:job", field: "views" },
  set: { table: "documents", rowId: "documents:job", field: "tags" },
  text: { table: "documents", rowId: "documents:job", field: "title" },
};

type Intent =
  | { op: "splice"; index: number; delete: number; insert: string }
  | { op: "add"; delta: number }
  | { op: "add" | "delete"; value: string };

type Authored = FunctionReturnType<typeof api.protocol.author>;

type Answer<T> = { ok: T } | { refused: string | undefined };

const ACTIONS = ["a", "b", "c", "d"] as const;
const MEMBERS = ["x", "y", "z"] as const;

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

/**
 * What the fields must hold after every step: a count is the sum of every add that landed; a set
 * member is present once an add of it landed after every job delete of it, since a job's delete
 * covers what the field held and a device group here names an empty context; a text is its
 * splices applied in order.
 */
class Model {
  count = 0;
  text = "";
  readonly members = new Set<string>();
  readonly actions = new Map<string, { kind: Kind; intent: Intent; answer: Authored }>();
  readonly counters: Record<Kind, number> = { count: 0, set: 0, text: 0 };
  readonly groups: Record<Kind, number> = { count: 0, set: 0, text: 0 };

  apply(kind: Kind, intent: Intent, hosted: boolean) {
    this.groups[kind] += 1;
    if (intent.op === "splice") {
      this.text =
        this.text.slice(0, intent.index) +
        intent.insert +
        this.text.slice(intent.index + intent.delete);
    } else if ("delta" in intent) {
      this.count += intent.delta;
    } else if (intent.op === "add") {
      this.members.add(intent.value);
    } else if (hosted) {
      this.members.delete(intent.value);
    }
  }
}

class Run {
  readonly host = new Host();
  readonly model = new Model();
  devices = 0;

  constructor(readonly tc: hegel.TestCase) {}

  intent(kind: Kind, inRange = false): Intent {
    if (kind === "count") {
      return { op: "add", delta: this.tc.draw(gs.integers({ minValue: -3, maxValue: 5 })) };
    }
    if (kind === "set") {
      return {
        op: this.tc.draw(gs.sampledFrom(["add", "delete"] as const)),
        value: this.tc.draw(gs.sampledFrom(MEMBERS)),
      };
    }
    const length = this.model.text.length;
    const index = this.tc.draw(
      gs.integers({ minValue: 0, maxValue: inRange ? length : length + 1 }),
    );
    const remove =
      index > length ? 0 : this.tc.draw(gs.integers({ minValue: 0, maxValue: length - index }));
    return {
      op: "splice",
      index,
      delete: remove,
      insert: this.tc.draw(gs.sampledFrom(inRange ? ["p", "qr"] : ["", "p", "qr"])),
    };
  }

  /** A job's `author` call, or one inside a mutation that also writes a row and then throws. */
  async job(
    kind: Kind,
    action: string,
    intent: Intent,
    thrown: boolean,
  ): Promise<Answer<Authored>> {
    const args = { ...fields[kind], kind, action, intent };
    if (!thrown) return await outcome(this.host.convex.mutation(api.protocol.author, args));
    return await outcome(
      this.host.convex.run(async (ctx) => {
        await ctx.db.insert("blobs", {
          hash: `row:${action}`,
          bytes: 0,
          chunks: 0,
          createdAt: 0,
          updatedAt: 0,
        });
        await ctx.runMutation(api.protocol.author, args);
        throw new Error("rolled back");
      }),
    );
  }

  landed(kind: Kind, action: string, intent: Intent, answer: Authored) {
    this.model.counters[kind] += 1;
    this.model.actions.set(action, { kind, intent, answer });
    this.model.apply(kind, intent, true);
  }

  async author(kind: Kind, thrown: boolean) {
    const action = this.tc.draw(gs.sampledFrom(ACTIONS));
    const prior = this.model.actions.get(action);
    const on = prior?.kind ?? kind;
    const intent =
      prior !== undefined && this.tc.draw(gs.booleans()) ? prior.intent : this.intent(on);
    const answer = await this.job(on, action, intent, thrown);
    const outOfRange =
      intent.op === "splice" &&
      (intent.index > this.model.text.length || (intent.delete === 0 && intent.insert === ""));
    if (thrown) {
      const reused = prior !== undefined && JSON.stringify(prior.intent) !== JSON.stringify(intent);
      expect(answer).toEqual({
        refused: reused
          ? "EMBEDDED_MUTATION_ID_REUSE"
          : outOfRange
            ? "intentMismatch"
            : "rolled back",
      });
      return;
    }
    if (prior !== undefined) {
      if (JSON.stringify(prior.intent) === JSON.stringify(intent)) {
        expect(answer).toEqual({ ok: { ...prior.answer, applied: false } });
      } else {
        expect(answer).toEqual({ refused: "EMBEDDED_MUTATION_ID_REUSE" });
      }
      return;
    }
    if (outOfRange) {
      expect(answer).toEqual({ refused: "intentMismatch" });
      return;
    }
    if (!("ok" in answer)) throw new Error(`job refused: ${answer.refused}`);
    const authored = answer.ok;
    expect(authored.applied).toBe(true);
    expect(authored.actorId).toBe(await hostedWriter(fields[on], 0));
    expect(hostedActor(authored.actorId)).toBe(authored.actorId);
    expect(authored.counter).toBe(String(this.model.counters[on]));
    this.landed(on, action, intent, authored);
  }

  /** A device group with an empty context, or one forged under the field's hosted writer. */
  async device(kind: "count" | "set", forged: boolean) {
    const intent = this.intent(kind);
    const operations = FieldEngine.stateless(kind, intent);
    if (!operations) throw new Error("not a stateless intent");
    this.devices += 1;
    const actor = forged
      ? unhex(await hostedWriter(fields[kind], 0))
      : unhex(`dd${this.devices.toString(16).padStart(30, "0")}`);
    const counter = forged ? BigInt(this.model.counters[kind]) : 0n;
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
    this.model.apply(kind, intent, false);
  }

  async field(kind: Kind): Promise<Doc<"fields"> | null> {
    const at = fields[kind];
    return await this.host.convex.run(
      async (ctx) =>
        await ctx.db
          .query("fields")
          .withIndex("by_table_and_rowid_and_field", (q) =>
            q.eq("table", at.table).eq("rowId", at.rowId).eq("field", at.field),
          )
          .unique(),
    );
  }

  /**
   * Convex serializes two jobs under OCC and convex-test runs them one at a time, so the race is
   * staged: job B derives its group from the snapshot job A also reads, A commits, and B's stale
   * group then reaches placement: the same bytes as A's are A's group, any other is refused.
   */
  async stale(kind: Kind) {
    if ((await this.field(kind)) === null) return;
    const intent = this.intent(kind, true);
    const hosted = unhex(await hostedWriter(fields[kind], 0));
    const derived = await this.host.convex.run(async (ctx) => {
      const field = await ctx.db.get(await this.host.fieldIdIn(ctx, fields[kind]));
      if (field === null) throw new Error("field missing");
      const engine = (await new Fields(ctx).fold(field)).engine;
      return (await engine.author(kind, hosted, intent))?.bytes.slice().buffer;
    });
    if (derived === undefined) return;
    const action = `stale:${this.model.actions.size}`;
    const first = this.intent(kind, true);
    const landed = await this.job(kind, action, first, false);
    if (!("ok" in landed)) throw new Error(`job refused: ${landed.refused}`);
    this.landed(kind, action, first, landed.ok);
    const judged = await this.host.convex.run(async (ctx) => {
      const field = await ctx.db.get(await this.host.fieldIdIn(ctx, fields[kind]));
      if (field === null) throw new Error("field missing");
      const frames = [Frame.decode(new Uint8Array(derived))];
      return new Admission(
        await Rows.open(ctx, field, await new Fields(ctx).canonical(field), frames),
        rootKind(kind),
      ).judge(frames, new Set());
    });
    expect(judged).toEqual(
      JSON.stringify(intent) === JSON.stringify(first)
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
      expect(new Set(groups).size).toBe(groups.length);
      expect(groups.filter((id) => id.startsWith(hosted))).toHaveLength(this.model.counters[kind]);
    }
  }
}

describe("a hosted job authors merge groups under the field's hosted writer", () => {
  test("under drawn jobs, retries, rollbacks, refusals, stale snapshots and device pushes, a job authors only as its epoch's hosted writer, applies one group per action, lands with its row writes or not at all, spends no counter on a refusal, never forks its chain, and converges with device groups", async () => {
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
            await run.author(kind, false);
            break;
          case "rollback":
            await run.author(kind, true);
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
    ["count", fields.count, { op: "add", delta: 1 }],
    ["set", fields.set, { op: "add", value: "tag" }],
  ] as const)(
    "a %s job authors from the checkpoint's clock and the tail, in the same reads at 1x and 10x history, as the folded field would",
    async (kind, at, intent) => {
      const job = async (history: number) => {
        const host = new Host();
        for (let run = 0; run < history; run += 1) {
          await host.convex.mutation(api.protocol.author, {
            ...at,
            kind,
            action: `history:${run}`,
            intent: { ...intent, ...("value" in intent ? { value: `v${run}` } : {}) },
          });
        }
        await host.folds();
        const hosted = unhex(await hostedWriter(at, 0));
        const expected = await host.convex.run(async (ctx) => {
          const field = await ctx.db.get(await host.fieldIdIn(ctx, at));
          if (field === null) throw new Error("field missing");
          const engine = (await new Fields(ctx).fold(field)).engine;
          return hex((await engine.author(kind, hosted, intent))?.bytes ?? new Uint8Array());
        });
        const authored = await host.measure((ctx) =>
          ctx.runMutation(api.protocol.author, { ...at, kind, action: "measured", intent }),
        );
        expect(authored.result.applied).toBe(true);
        const bytes = await host.convex.run(async (ctx) => {
          const effect = await ctx.db
            .query("effects")
            .withIndex("by_actorid", (q) => q.eq("actorId", hex(hosted)))
            .order("desc")
            .first();
          return hex(new Uint8Array(effect?.bytes ?? new ArrayBuffer(0)));
        });
        expect(bytes).toBe(expected);
        return authored.cost;
      };
      const small = await job(64);
      const large = await job(640);
      console.log(JSON.stringify({ kind, small, large }));
      expect(large.documentsRead).toBeLessThanOrEqual(small.documentsRead + 4);
      expect(large.bytesRead).toBeLessThanOrEqual(small.bytesRead + small.bytesRead / 4 + 4_096);
    },
  );

  // Read cost laws: a splice reads the scalar it anchors after and the ones it removes from the
  // text's projection, and the unfolded tail; ten times the history and the text may add an order
  // page on the path, never what the history holds.
  test("a job's text splice authors from the text's projection, in reads flat within a log factor at 1x and 10x history and text, as the folded field would", async () => {
    const job = async (history: number) => {
      const host = new Host();
      const typist = new Typist(fields.text);
      // Past the last fold due, 24 groups stay in the unfolded tail at both sizes.
      await grow(host, typist, history + 24);
      const intent = {
        op: "splice",
        index: Math.floor(typist.length / 2),
        delete: 2,
        insert: "yz",
      } as const;
      const hosted = unhex(await hostedWriter(fields.text, 0));
      const expected = await host.convex.run(async (ctx) => {
        const field = await ctx.db.get(await host.fieldIdIn(ctx, fields.text));
        if (field === null) throw new Error("field missing");
        const engine = (await new Fields(ctx).fold(field)).engine;
        return hex((await engine.author("text", hosted, intent))?.bytes ?? new Uint8Array());
      });
      const authored = await host.measure((ctx) =>
        ctx.runMutation(api.protocol.author, {
          ...fields.text,
          kind: "text",
          action: "measured",
          intent,
        }),
      );
      expect(authored.result.applied).toBe(true);
      const bytes = await host.convex.run(async (ctx) => {
        const effect = await ctx.db
          .query("effects")
          .withIndex("by_actorid", (q) => q.eq("actorId", hex(hosted)))
          .order("desc")
          .first();
        return hex(new Uint8Array(effect?.bytes ?? new ArrayBuffer(0)));
      });
      expect(bytes).toBe(expected);
      const text = "a".repeat(typist.length);
      const value = await host.convex.run(async (ctx) => {
        const field = await ctx.db.get(await host.fieldIdIn(ctx, fields.text));
        if (field === null) throw new Error("field missing");
        return (await new Fields(ctx).fold(field)).engine.materialize("text");
      });
      expect(value).toBe(`${text.slice(0, intent.index)}yz${text.slice(intent.index + 2)}`);
      return authored.cost;
    };
    const small = await job(480);
    const large = await job(4_800);
    console.log(JSON.stringify({ kind: "text", small, large }));
    const factor = Math.log(4_800) / Math.log(480);
    expect(large.documentsRead).toBeLessThanOrEqual(Math.ceil(small.documentsRead * factor));
    expect(large.bytesRead).toBeLessThanOrEqual(Math.ceil(small.bytesRead * factor));
  });
});
