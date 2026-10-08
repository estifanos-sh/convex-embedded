import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { api, internal } from "../../src/component/_generated/api";
import { record } from "../../src/lib/record";
import { Fields } from "../../src/component/merge/field";
import { LEAF_BYTES } from "../../src/component/merge/tree";
import { decodeScalarText, Frame } from "../../src/merge/frame";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { Carrier, finalLineage } from "../testkit/merge/lineage";
import { Typist } from "../testkit/typist";

vi.setConfig({ testTimeout: 300_000 });

// Scheduled images and collection run only when a case runs them, so what a cut stands on is drawn.
beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

const at: Address = { table: "documents", rowId: "documents:cut", field: "title" };

/**
 * The base a replay diffs a write against is the field at the carried group's cut: the arena's
 * state with the tail frames its author had seen, whether its context is everything the field
 * holds or it races work its author had not seen. Either answers what the fold of that cut renders.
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
    const [cut, scalars] = await host.convex.run(
      async (ctx) =>
        await Promise.all([
          ctx.runQuery(api.protocol.cut, { ...at, kind: "text", update: chosen.payload }),
          ctx.runQuery(api.protocol.scalars, {
            ...at,
            kind: "text",
            update: chosen.payload,
            indexes,
          }),
        ]),
    );
    expect(cut.value).toBe(chosen.text);
    const folded = await host.convex.run(async (ctx) => {
      const field = await new Fields(ctx).read(at);
      if (field === null) return undefined;
      return host.logged(field._id).at("text", Frame.decode(new Uint8Array(chosen.payload)));
    });
    expect(folded?.value ?? "").toBe(chosen.text);
    expect(scalars.map((scalar) => (scalar === null ? null : new Uint8Array(scalar)))).toEqual(
      (folded?.scalars ?? []).map((scalar) => decodeScalarText(scalar) ?? null),
    );
  }, settings(40));
});

/**
 * A carried group's cut is rebuilt from the newest root the field keeps inside its context, so a
 * replay is judged exactly however many groups raced it, back to the oldest kept root. Only a
 * context older than every root the field keeps, its state collected below the image floor, is
 * stale: the deployment answers the field as it stands and the group is judged by its admission
 * alone, admitted and merged with what it had not seen. A context holding none of the field's
 * groups stands on the empty field, which nothing need keep.
 */
test("a replay's cut is stale only once collection took every root inside its context", async () => {
  const host = new Host();
  const lineage = await finalLineage(at.table, at.rowId, at.field);
  const carrier = new Carrier();
  const scoped = (payload: ArrayBuffer) => carrier.update(new Uint8Array(payload), lineage).buffer;
  const cut = async (payload: ArrayBuffer) =>
    await host.convex.run(
      async (ctx) => await ctx.runQuery(api.protocol.cut, { ...at, kind: "text", update: payload }),
    );
  const late = new Typist(at, "11223344556677889900aabbccddeeff");
  const first = await late.splice(0, 0, "s");
  expect((await host.push([first.effect])).result.outcome).toBe("applied");
  scoped(first.effect.payload);
  first.commit();
  const writer = new Typist(at);
  const typed = "w".repeat(1024);
  for (let round = 0; round < 80; round += 1) {
    const step = await writer.splice(writer.length, 0, typed);
    expect((await host.push([step.effect])).result.outcome).toBe("applied");
    scoped(step.effect.payload);
    step.commit();
  }
  const empty = await new Typist(at, "99887766554433221100ffeeddccbbaa").splice(0, 0, "e");
  const emptyCut = await cut(scoped(empty.effect.payload));
  expect(emptyCut.stale).toBeUndefined();
  expect(emptyCut.value).toBe("");
  const racing = await late.splice(1, 0, "r");
  const racingCut = await cut(scoped(racing.effect.payload));
  expect(racingCut.stale).toBeUndefined();
  expect(racingCut.value).toBe("s");
  const fieldId = await host.fieldId(at);
  await host.convex.mutation(internal.protocol.image, { fieldId });
  await host.convex.mutation(internal.protocol.collect, { fieldId, limit: 4096 });
  const staleCut = await cut(scoped(racing.effect.payload));
  expect(staleCut.stale).toBe(true);
  expect((await host.push([racing.effect])).result.outcome).toBe("applied");
  const [read] = await host.convex.query(api.protocol.materialize, {
    rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
  });
  const value = String(record(read?.values)?.[at.field]);
  expect(value).toHaveLength(2 + 80 * typed.length);
  expect(value.includes("sr")).toBe(true);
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
          ...(marked ? { shape: { kind: "text", marks: true } } : {}),
        }),
    );
    expect(cut.value).toEqual(marked ? { text: "", marks: [] } : "");
  }, settings(8));
});

/**
 * What a cut of the group after `history` groups costs once `racing` more groups landed past it.
 * Each group rewrites the whole text, so the text a cut renders stays two scalars whatever the
 * history beneath it.
 */
async function racingCut(history: number, racing: number) {
  const host = new Host();
  const typist = new Typist(at);
  const lineage = await finalLineage(at.table, at.rowId, at.field);
  const carrier = new Carrier();
  let raced: ArrayBuffer | undefined;
  for (let step = 0; step < history + racing; step += 1) {
    const splice = await typist.splice(0, typist.length, "ab");
    const scoped = carrier.update(new Uint8Array(splice.effect.payload), lineage).buffer;
    if (step === history) raced = scoped;
    expect((await host.push([splice.effect])).result.outcome).toBe("applied");
    splice.commit();
  }
  if (raced === undefined) throw new Error("no raced group");
  const update = raced;
  const { result, cost } = await host.measure(
    async (ctx) => await ctx.runQuery(api.protocol.cut, { ...at, kind: "text", update }),
  );
  expect(result.stale).toBeUndefined();
  expect(result.value).toBe("ab");
  return cost;
}

/**
 * A racing replay's cut costs the groups placed since its author's cut and the root it stands on,
 * read through the versions those groups superseded, never the history before it beyond a log
 * factor: the same racing groups after 1x and 10x the history.
 */
test("a racing replay's cut costs what raced it, flat beside 1x and 10x the history before", async () => {
  await hegel.testAsync(async (tc) => {
    const racing = tc.draw(gs.integers({ minValue: 1, maxValue: 16 }));
    const one = await racingCut(24, racing);
    const ten = await racingCut(240, racing);
    console.log(JSON.stringify({ racing, one, ten }));
    // The root's pages and the versions the racing groups superseded, a page path deeper at most:
    // under ten times the history each racing group's path holds one more leaf version.
    expect(ten.queries).toBeLessThanOrEqual(one.queries + 4);
    expect(ten.documentsRead).toBeLessThanOrEqual(2 * one.documentsRead);
    expect(ten.bytesRead).toBeLessThanOrEqual(2 * one.bytesRead + racing * LEAF_BYTES);
  }, settings(3));
});
