import { v } from "convex/values";
import { beforeEach, describe, expect, test } from "vitest";

import type { OperationId } from "../../src/merge/binding";
import { hex, hostedWriter } from "../../src/merge/identity";
import { Token } from "../../src/merge/token";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { Host } from "../testkit/hosted";
import { branded } from "../testkit/id";
import { Job, jobComponent } from "../testkit/job";
import * as fn from "../testkit/registered";

const schema = defineEmbeddedSchema({
  counters: replicatedTable({ owner: v.string(), value: e.count(), members: e.set(v.string()) }),
});

const row = { _id: "counters:1", _creationTime: 1, owner: "o", value: 0, members: [] };
const counter = branded("counters", row._id);

describe("ctx.db.field from application server code", () => {
  const embedded = defineEmbedded({ component: jobComponent, schema });
  // A fresh deployment per test: the hosted writer's counter is the field's, so a sibling's edits
  // would move every counter this file asserts on.
  let hosted: Host;
  beforeEach(() => {
    hosted = new Host();
  });
  const run = (registered: unknown, args: unknown, job?: (ctx: Job) => void) =>
    hosted.convex.run(async (ctx) => {
      const context = new Job(ctx, [row]);
      job?.(context);
      return await fn.invoke(registered, context.context, args);
    });

  test("an internal job mutation edits through ctx.db.field as the field's hosted writer, and returns the identity it authored", async () => {
    const tally = embedded.replicated.internalMutation({
      args: { delta: v.number() },
      handler: async (ctx, args) => ({
        id: await ctx.db.field("counters", counter, "value").add({ delta: BigInt(args.delta) }),
      }),
    });
    const first = (await run(tally, { delta: 4 })) as { id: OperationId<unknown> };
    const second = (await run(tally, { delta: 4 })) as { id: OperationId<unknown> };
    const writer = await hostedWriter({ table: "counters", rowId: row._id, field: "value" }, 0);
    for (const [counted, { id }] of [first, second].entries()) {
      const named = Token.decode(id);
      expect(hex(named?.raw.subarray(0, 16) ?? new Uint8Array())).toBe(writer);
      expect(
        new DataView((named?.raw ?? new Uint8Array(24)).slice(16, 24).buffer).getBigUint64(0),
      ).toBe(BigInt(counted));
    }
  });

  test("a job's edit dirties the pages that hold its row, by id alone", async () => {
    const tally = embedded.replicated.internalMutation({
      args: {},
      handler: async (ctx) => {
        await ctx.db.field("counters", counter, "value").add({ delta: 1n });
        return null;
      },
    });
    let changed: unknown[] = [];
    await run(tally, {}, (job) => {
      changed = job.changed;
    });
    expect(changed).toEqual([{ rows: [{ table: "counters", id: row._id, keys: [] }] }]);
  });

  test("a job editing a missing row or a plain field is refused before the component", async () => {
    const tally = embedded.replicated.internalMutation({
      args: { id: v.string(), field: v.string() },
      handler: async (ctx, args) => {
        // The refusals under test are of names the declared types rule out.
        const edit = ctx.db.field as unknown as (
          table: string,
          id: string,
          field: string,
        ) => { add(args: { delta: bigint }): Promise<unknown> };
        await edit("counters", args.id, args.field).add({ delta: 1n });
        return null;
      },
    });
    await expect(run(tally, { id: "counters:404", field: "value" })).rejects.toMatchObject({
      data: { code: "EMBEDDED_INVALID_ARGUMENT" },
    });
    await expect(run(tally, { id: row._id, field: "owner" })).rejects.toMatchObject({
      data: { code: "EMBEDDED_INVALID_ARGUMENT" },
    });
  });
});
