import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { v } from "convex/values";
import { expect, test } from "vitest";

import { EmbeddedError } from "../../src/lib/error";
import { defineLocal } from "../../src/local/internal";
import { LocalRunner } from "../../src/runtime/runner";
import type { OnUpdateCallback, OnUpdateErrorCallback } from "../../src/runtime/watch";
import { defineEmbeddedSchema, localTable } from "../../src/schema/define";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath, until } from "../testkit/runtime";

const schema = defineEmbeddedSchema({ notes: localTable({ text: v.string() }) });
const local = defineLocal(schema);

/** Whether the field the query reads has reached the device yet. */
class Gate {
  pending = true;
}

/** A query that reads a field the device holds only as a manifest until `gate` opens. */
function notes(gate: Gate) {
  return {
    count: local.query({
      args: {},
      handler: async (ctx) => {
        const rows = await ctx.db.query("notes").collect();
        if (gate.pending) throw new EmbeddedError("EMBEDDED_FIELD_PENDING");
        return rows.length;
      },
    }),
    add: local.mutation({
      args: {},
      handler: async (ctx) => {
        await ctx.db.insert("notes", { text: "n" });
      },
    }),
  };
}

/** What a watch last answered: a value, or an error's code. */
type Answer = { value: unknown } | { code: string };

/**
 * A watch whose run reads a field the device holds only as a manifest loads while the device is
 * connected (its page discloses the field, which loads it): it answers `undefined` and no error.
 * Offline nothing can load the field, so it answers `EMBEDDED_FIELD_PENDING`. Moving between
 * connected and offline answers again by the same rule; once the field lands, the next change of
 * what the run read answers its value, and a field that becomes pending again after a value loads
 * or answers why in its place. A watch never answers the same loading twice in a row.
 */
test("a watch reading a pending field loads while connected and answers why offline", async () => {
  await hegel.testAsync(async (tc) => {
    const moves = tc.draw(
      gs.arrays(gs.sampledFrom(["connect", "disconnect", "land", "unland", "write"] as const), {
        minSize: 0,
        maxSize: 8,
      }),
    );
    const store = await openNativeStore(nativeModule().Store, temporaryPath("pending"));
    const gate = new Gate();
    const functions = notes(gate);
    await store.setup(schema.runtime);
    const runner = new LocalRunner({}, store, schema.runtime, {
      localModules: { "local/notes": () => Promise.resolve(functions) },
    });
    await runner.local.ready;
    const answers: Answer[] = [];
    const answered: OnUpdateCallback = (value) => answers.push({ value });
    const failed: OnUpdateErrorCallback = (error) =>
      answers.push({ code: error instanceof EmbeddedError ? error.code : String(error) });
    const stop = runner.watch(functions.count, {}, answered, failed);
    let connected = false;
    let rows = 0;
    const expected = (): Answer =>
      gate.pending
        ? connected
          ? { value: undefined }
          : { code: "EMBEDDED_FIELD_PENDING" }
        : { value: rows };
    const settled = async () => {
      const want = JSON.stringify(expected());
      await until(() => JSON.stringify(answers.at(-1)) === want);
    };
    try {
      await settled();
      for (const move of moves) {
        if (move === "connect" || move === "disconnect") {
          if ((move === "connect") === connected) continue;
          connected = move === "connect";
          runner.remote.connected?.(connected);
        } else {
          if (move === "land") gate.pending = false;
          if (move === "unland") gate.pending = true;
          await runner.mutation(functions.add, {});
          rows += 1;
        }
        await settled();
      }
      for (const [at, answer] of answers.entries()) {
        const before = answers[at - 1];
        expect(
          before !== undefined &&
            "value" in before &&
            "value" in answer &&
            before.value === undefined &&
            answer.value === undefined,
          `answers ${JSON.stringify(answers)}`,
        ).toBe(false);
      }
    } finally {
      stop();
      runner.close();
      await store.close();
    }
  }, settings(24));
}, 120_000);
