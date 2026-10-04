import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { record } from "../../src/lib/record";
import { Fields } from "../../src/component/merge/field";
import { decodeScalarText, Frame } from "../../src/merge/frame";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { Carrier, finalLineage } from "../testkit/merge/lineage";
import { grow, Typist } from "../testkit/typist";

vi.setConfig({ testTimeout: 300_000 });

const at: Address = { table: "documents", rowId: "documents:cut", field: "title" };

/**
 * The base a replay diffs a write against is the field at the carried group's cut: read from the
 * projection when the group's context is everything the field holds, and by folding the field when
 * it races work its author had not seen. Both answer what the fold of that cut renders.
 */
test("a carried group's cut is the text its author held, current or racing later groups", async () => {
  await hegel.testAsync(async (tc) => {
    const host = new Host();
    const typist = new Typist(at);
    const lineage = await finalLineage(at.table, at.rowId, at.field);
    // The deployment holds the typist's groups under the field's lineage, which their roots bind.
    const carrier = new Carrier();
    const scoped = (payload: ArrayBuffer) =>
      carrier.update(new Uint8Array(payload), lineage).buffer;
    let text: string[] = [];
    const held: { payload: ArrayBuffer; text: string }[] = [];
    for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 8 })); step > 0; step -= 1) {
      const index = tc.draw(gs.integers({ minValue: 0, maxValue: text.length }));
      const remove = tc.draw(gs.integers({ minValue: 0, maxValue: text.length - index }));
      const insert = tc.draw(gs.sampledFrom(["", "a", "bc", "é😀"]));
      if (remove === 0 && insert === "") continue;
      const splice = await typist.splice(index, remove, insert);
      held.push({ payload: scoped(splice.effect.payload), text: text.join("") });
      const pushed = await host.push([splice.effect]);
      expect(pushed.result.outcome).toBe("applied");
      splice.commit();
      text = text.toSpliced(index, remove, ...Array.from(insert));
    }
    const next = await typist.splice(text.length, 0, "z");
    held.push({ payload: scoped(next.effect.payload), text: text.join("") });
    const chosen = held[tc.draw(gs.integers({ minValue: 0, maxValue: held.length - 1 }))];
    if (chosen === undefined) return;
    const indexes = Array.from(chosen.text, (_, index) => index);
    const cut = await host.convex.run(
      async (ctx) =>
        await ctx.runQuery(api.protocol.cut, {
          ...at,
          kind: "text",
          update: chosen.payload,
          indexes,
        }),
    );
    expect(cut.value).toBe(chosen.text);
    const folded = await host.convex.run(async (ctx) => {
      const field = await new Fields(ctx).read(at);
      if (field === null) return undefined;
      return (await new Fields(ctx).fold(field)).engine.at(
        "text",
        Frame.decode(new Uint8Array(chosen.payload)),
      );
    });
    expect(folded?.value ?? "").toBe(chosen.text);
    expect(cut.scalars.map((scalar) => (scalar === null ? null : new Uint8Array(scalar)))).toEqual(
      (folded?.scalars ?? []).map((scalar) => decodeScalarText(scalar) ?? null),
    );
  }, settings(40));
});

/**
 * A carried group whose context does not hold the cut the field's checkpoint folded is stale: the
 * state no longer holds the history its cut would read, so the deployment answers the field as it
 * stands and the group is judged by its admission alone, admitted and merged with what it had not
 * seen.
 */
test("a replay's cut that predates the checkpoint is stale, and its group is admitted and merges", async () => {
  const host = new Host();
  const writer = new Typist(at);
  await grow(host, writer, 48);
  const lineage = await finalLineage(at.table, at.rowId, at.field);
  const carrier = new Carrier();
  const scoped = (payload: ArrayBuffer) => carrier.update(new Uint8Array(payload), lineage).buffer;
  const cut = async (payload: ArrayBuffer) =>
    await host.convex.run(
      async (ctx) =>
        await ctx.runQuery(api.protocol.cut, { ...at, kind: "text", update: payload, indexes: [] }),
    );
  const typed = "a".repeat(48);
  const late = new Typist(at, "11223344556677889900aabbccddeeff");
  const stale = await late.splice(0, 0, "s");
  const staleCut = await cut(scoped(stale.effect.payload));
  expect(staleCut.stale).toBe(true);
  expect(staleCut.value).toBe(typed);
  expect((await host.push([stale.effect])).result.outcome).toBe("applied");
  const [read] = await host.convex.query(api.protocol.materialize, {
    rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
  });
  const value = String(record(read?.values)?.[at.field]);
  expect(value.replace("s", "")).toBe(typed);
  expect(value).toHaveLength(49);
});

/**
 * A restore opens its epoch on a checkpoint without an arena, which a scheduled rebuild derives:
 * until it does, a carried group authored on the restored field reads its cut as the fold of that
 * checkpoint and its tail does, never an invariant.
 */
test("a carried group's cut before a restore's arena is rebuilt reads as the restored field", async () => {
  const host = new Host();
  const writer = new Typist(at);
  await grow(host, writer, 16);
  const row = { table: at.table, rowId: at.rowId };
  const { revId } = await host.convex.mutation(api.rev.create, { ...row, deleted: false });
  await grow(host, writer, 16);
  const restored = await host.convex.mutation(api.rev.restore, { ...row, revId });
  expect(restored.status).toBe("active");
  const carried = await host.convex.run(async (ctx) => {
    const field = await new Fields(ctx).read(at);
    if (field === null) throw new Error("the restore left no field");
    const frame = (await new Fields(ctx).fold(field)).engine.authored(
      new Uint8Array(16).fill(0x5a),
      [{ type: "textInsert", address: null, after: null, text: new TextEncoder().encode("x") }],
    );
    return frame.bytes.slice().buffer;
  });
  const cut = await host.convex.run(
    async (ctx) =>
      await ctx.runQuery(api.protocol.cut, {
        ...at,
        kind: "text",
        update: carried,
        indexes: [0],
      }),
  );
  expect(cut.value).toBe("a".repeat(16));
  expect(cut.stale).toBeUndefined();
});

/**
 * A carried group on a field no group has reached yet (a row whose insert seeded it empty) reads
 * its cut as the field's empty value in its declared shape: a rich text as `{ text, marks }`, as
 * every other read of it answers, so a handler that reads the marks of an empty block never
 * finds a bare string on the deployment that its device never saw.
 */
test("a cut of a field no group reached reads as its shape's empty value", async () => {
  await hegel.testAsync(async (tc) => {
    const host = new Host();
    const marked = tc.draw(gs.booleans());
    const empty: Address = {
      table: "blocks",
      rowId: `blocks:${tc.draw(gs.integers({ minValue: 0, maxValue: 99 }))}`,
      field: "content",
    };
    const typed = await new Typist(empty).splice(0, 0, tc.draw(gs.sampledFrom(["a", "bc"])));
    const cut = await host.convex.run(
      async (ctx) =>
        await ctx.runQuery(api.protocol.cut, {
          ...empty,
          kind: "text",
          update: typed.effect.payload,
          indexes: [],
          ...(marked ? { shape: { kind: "text", marks: true } } : {}),
        }),
    );
    expect(cut.value).toEqual(marked ? { text: "", marks: [] } : "");
  }, settings(8));
});
