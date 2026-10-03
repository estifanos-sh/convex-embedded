import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Fields } from "../../src/component/merge/field";
import { decodeScalarText, Frame } from "../../src/merge/frame";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { Carrier, finalLineage } from "../testkit/merge/lineage";
import { Typist } from "../testkit/typist";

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
