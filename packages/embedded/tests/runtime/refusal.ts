import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexError, v } from "convex/values";
import { expect, test } from "vitest";

import { api } from "../../src/component/_generated/api";
import { EmbeddedError } from "../../src/lib/error";
import { ADMISSION_CODES } from "../../src/merge/refusal";
import { LocalRunner } from "../../src/runtime/runner";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { defineEmbedded } from "../../src/server/define";
import type { MergeFieldKind } from "../../src/storage/types";
import { Host } from "../testkit/hosted";
import { Job, jobComponent } from "../testkit/job";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import * as fn from "../testkit/registered";
import { temporaryPath } from "../testkit/runtime";
import { text } from "../testkit/value";

/**
 * An authoring refusal is the same typed answer wherever the write ran: the device runtime's
 * `EmbeddedError` and the deployment's `ConvexError` carry one code and, for an inadmissible
 * append, one refusal from the vocabulary both engines share. Malformed input is
 * `EMBEDDED_INVALID_ARGUMENT` on both, with no refusal. Either way the write authors nothing:
 * the field's writer authors the same next group it would have (the Counter law), and the field
 * holds what it held.
 */

const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    owner: v.string(),
    views: e.count(),
    tags: e.set(v.string()),
    title: e.text(),
    outline: e.doc(v.any()),
  }),
});
const embedded = defineEmbedded({ component: jobComponent, schema });

/** The one handler both sides run: a patch of the values `write` builds from the step. */
const write = embedded.replicated.mutation({
  args: { id: v.id("documents"), step: v.any() },
  handler: async (ctx, { id, step }: { id: never; step: Step }) => {
    await ctx.db.patch(id, written(step) as never);
    return null;
  },
});

type Step =
  | { kind: "insertion"; scalar: string; length: number }
  | { kind: "member"; members: string[]; foreign: unknown; at: number }
  | { kind: "projection"; keys: number }
  | { kind: "fraction"; views: number }
  | { kind: "commands"; members: number };

/** The values a step patches, built in the handler so its arguments stay small. */
function written(step: Step): Record<string, unknown> {
  switch (step.kind) {
    case "insertion":
      return { title: step.scalar.repeat(step.length) };
    case "member":
      return {
        tags: [...step.members.slice(0, step.at), step.foreign, ...step.members.slice(step.at)],
      };
    case "projection":
      return {
        outline: { wide: Object.fromEntries(Array.from({ length: step.keys }, (_, i) => [i, i])) },
      };
    case "fraction":
      return { views: step.views };
    case "commands":
      return { tags: Array.from({ length: step.members }, (_, i) => `m${i}`) };
  }
}

const FIELDS: Record<Step["kind"], { field: string; kind: MergeFieldKind }> = {
  insertion: { field: "title", kind: "text" },
  member: { field: "tags", kind: "set" },
  projection: { field: "outline", kind: "doc" },
  fraction: { field: "views", kind: "count" },
  commands: { field: "tags", kind: "set" },
};

/** What each step must answer on both sides. */
const EXPECTED: Record<Step["kind"], Answer> = {
  insertion: { code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded" },
  member: { code: "EMBEDDED_INADMISSIBLE", refusal: "memberSchemaMismatch" },
  projection: { code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded" },
  fraction: { code: "EMBEDDED_INVALID_ARGUMENT" },
  commands: { code: "EMBEDDED_INVALID_ARGUMENT" },
};

type Answer = { code: unknown; refusal?: unknown };

function answer(error: unknown): Answer {
  if (error instanceof EmbeddedError)
    return error.refusal === undefined
      ? { code: error.code }
      : { code: error.code, refusal: error.refusal };
  if (error instanceof ConvexError) {
    const data: unknown = error.data;
    if (typeof data !== "object" || data === null) return { code: undefined };
    const code = "code" in data ? data.code : undefined;
    return "refusal" in data ? { code, refusal: data.refusal } : { code };
  }
  return { code: error instanceof Error ? error.message : String(error) };
}

async function refused(run: Promise<unknown>): Promise<Answer> {
  try {
    await run;
  } catch (error) {
    return answer(error);
  }
  return { code: "applied" };
}

function draw(tc: hegel.TestCase): Step {
  const kind = tc.draw(gs.sampledFrom(Object.keys(EXPECTED) as Step["kind"][]));
  switch (kind) {
    case "insertion":
      return {
        kind,
        scalar: tc.draw(gs.sampledFrom(["a", "é", "語", "😀"])),
        length: tc.draw(gs.integers({ minValue: 32_769, maxValue: 33_024 })),
      };
    case "member": {
      const members = tc.draw(gs.arrays(gs.sampledFrom(["x", "y", "z"]), { maxSize: 3 }));
      return {
        kind,
        members: [...new Set(members)],
        foreign: tc.draw(gs.sampledFrom([1, 2.5, true, null, ["x"], { x: "y" }])),
        at: tc.draw(gs.integers({ minValue: 0, maxValue: new Set(members).size })),
      };
    }
    case "projection":
      return { kind, keys: tc.draw(gs.integers({ minValue: 1_025, maxValue: 1_100 })) };
    case "fraction":
      return { kind, views: tc.draw(gs.sampledFrom([0.5, 1.25, -3.75])) };
    case "commands":
      return { kind, members: tc.draw(gs.integers({ minValue: 257, maxValue: 320 })) };
  }
}

/** The device: the handler run by the runtime over a native store, the row it inserted. */
class Device {
  private constructor(
    readonly runner: LocalRunner,
    readonly store: Awaited<ReturnType<typeof openNativeStore>>,
    readonly id: string,
  ) {}

  static async open(): Promise<Device> {
    const store = await openNativeStore(nativeModule().Store, temporaryPath("refusal"));
    const layout = schema.analysis.storeSchema;
    await store.setup(layout);
    const create = embedded.replicated.mutation({
      args: {},
      handler: async (ctx) =>
        await ctx.db.insert("documents", {
          owner: "o",
          views: 0,
          tags: [],
          title: "",
          outline: {},
        }),
    });
    const runner = new LocalRunner({ documents: { create, write } }, store, layout);
    const id = text(await runner.mutation("documents:create", {}));
    const device = new Device(runner, store, id);
    await runner.mutation("documents:write", { id, step: { kind: "fraction", views: 2 } });
    await runner.mutation("documents:write", {
      id,
      step: { kind: "insertion", scalar: "-", length: 3 },
    });
    await runner.mutation("documents:write", {
      id,
      step: { kind: "member", members: ["x"], foreign: "y", at: 0 },
    });
    return device;
  }

  async held(step: Step) {
    const { field, kind } = FIELDS[step.kind];
    const at = { table: "documents", rowId: this.id, field };
    const writer = await this.store.merge.writer.read(at, kind);
    return {
      group: Array.from(writer.group),
      value: await this.store.merge.value.read(at),
    };
  }
}

/** The deployment: the same handler as a mutation no device ran, authored as the hosted writer. */
class Deployment {
  readonly host = new Host();
  readonly row = { _id: "documents:job", _creationTime: 1, owner: "o", views: 0, tags: [] };

  async run(step: Step): Promise<unknown> {
    return await this.host.convex.run(
      async (ctx) =>
        await fn.invoke(write, new Job(ctx, [this.row], "documents:write", "public").context, {
          id: this.row._id,
          step,
        }),
    );
  }

  async held(step: Step) {
    const { field, kind } = FIELDS[step.kind];
    const at = { table: "documents", rowId: this.row._id, field };
    return await this.host.convex.run(async (ctx) => {
      const writer = await ctx.runQuery(api.protocol.writer, { ...at, kind });
      const [read] = await ctx.runQuery(api.protocol.materialize, {
        rows: [{ table: at.table, rowId: at.rowId, fields: [field] }],
      });
      return {
        group: Array.from(new Uint8Array(writer.group)),
        value: read?.values?.[field],
        effects: (await ctx.db.query("effects").collect()).length,
      };
    });
  }
}

test(
  "an authoring refusal answers one typed code and refusal on the device and the deployment, and authors nothing",
  {
    timeout: 600_000,
  },
  async () => {
    const device = await Device.open();
    const deployment = new Deployment();
    await deployment.run({ kind: "fraction", views: 2 });
    await deployment.run({ kind: "insertion", scalar: "-", length: 3 });
    await deployment.run({ kind: "member", members: ["x"], foreign: "y", at: 0 });
    await hegel.testAsync(async (tc) => {
      const step = draw(tc);
      const expected = EXPECTED[step.kind];
      if ("refusal" in expected) expect(ADMISSION_CODES).toContain(expected.refusal);

      const before = await device.held(step);
      expect(
        await refused(device.runner.mutation("documents:write", { id: device.id, step })),
      ).toEqual(expected);
      expect(await device.held(step)).toEqual(before);

      const hosted = await deployment.held(step);
      expect(await refused(deployment.run(step))).toEqual(expected);
      expect(await deployment.held(step)).toEqual(hosted);
    }, settings(24));
  },
);
