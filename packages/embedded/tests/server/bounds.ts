import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexError, v } from "convex/values";
import { expect, test } from "vitest";

import { MAX_PROJECTION_BYTES, fits } from "../../src/merge/limits";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { defineEmbedded } from "../../src/server/define";
import { component as componentApi, reference } from "../testkit/component";
import { branded } from "../testkit/id";
import { settings } from "../testkit/merge/history";
import * as fn from "../testkit/registered";

const schema = defineEmbeddedSchema({
  notes: replicatedTable({ body: v.string(), n: v.number() }),
});

const component = componentApi({
  protocol: { installation: {}, pull: reference("embedded") },
  rows: { changed: reference("embedded/rows:changed") },
});

const limitExceeded = (error: unknown) =>
  error instanceof ConvexError &&
  error.data.code === "EMBEDDED_INADMISSIBLE" &&
  error.data.refusal === "limitExceeded";

/**
 * A hosted replicated mutation refuses a row past Convex's 1 MiB document bound as the device
 * does, by the same measure, before the deployment's own commit would fail it untyped.
 */
test("a hosted row that would cross a Convex document's 1 MiB bound is refused typed and written nowhere", async () => {
  const embedded = defineEmbedded({ component, schema });
  const seeded = branded("notes", "notes:1");
  const write = embedded.replicated.mutation({
    args: { step: v.string(), size: v.number() },
    handler: async (ctx, args) => {
      if (args.step === "insert") {
        await ctx.db.insert("notes", { body: "x".repeat(args.size), n: 0 });
      } else if (args.step === "patch") {
        await ctx.db.patch("notes", seeded, { body: "y".repeat(args.size), n: 1 });
      } else {
        await ctx.db.replace("notes", seeded, { body: "z".repeat(args.size), n: 2 });
      }
    },
  });
  await hegel.testAsync(async (tc) => {
    const size = tc.draw(
      gs.integers({ minValue: MAX_PROJECTION_BYTES - 64, maxValue: MAX_PROJECTION_BYTES }),
    );
    const step = tc.draw(gs.sampledFrom(["insert", "patch", "replace"] as const));
    const written: unknown[] = [];
    const call = fn.invoke(
      write,
      {
        auth: { getUserIdentity: async () => null },
        db: {
          get: async () => ({ _id: "notes:1", _creationTime: 1, body: "", n: 0 }),
          normalizeId: () => "notes:1",
          insert: async (_table: string, value: unknown) => {
            written.push(value);
            return "notes:2";
          },
          patch: async (_table: string, _id: string, value: unknown) => {
            written.push(value);
          },
          replace: async (_table: string, _id: string, value: unknown) => {
            written.push(value);
          },
        },
        meta: {
          getFunctionMetadata: async () => ({ name: "notes:write", visibility: "public" }),
          getRequestMetadata: async () => ({ requestId: "request" }),
        },
        runMutation: async () => null,
      },
      { step, size },
    );
    if (fits({ body: "x".repeat(size), n: 0 })) {
      await call;
      expect(written).toHaveLength(1);
      return;
    }
    await expect(call).rejects.toSatisfy(limitExceeded);
    expect(written).toEqual([]);
  }, settings(40));
});
