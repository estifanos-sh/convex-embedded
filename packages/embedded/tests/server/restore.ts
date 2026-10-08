import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { record } from "../../src/lib/record";
import { settings } from "../testkit/merge/history";
import { Saves } from "../testkit/saves";
import { Scaling, type Shape, type Work } from "../testkit/scaling";

vi.setConfig({ testTimeout: 1_800_000 });

type Row = Record<string, unknown>;

/** A rich text of `length` characters holding `marks` bold marks of `span` characters each. */
function content(length: number, marks: number, span: number) {
  const text = "abcdefghij".repeat(Math.ceil(length / 10)).slice(0, length);
  const stride = Math.max(1, Math.floor(length / Math.max(1, marks)));
  return {
    text,
    marks: Array.from({ length: marks }, (_, at) => ({
      from: Math.min(at * stride, length - 1),
      to: Math.min(at * stride + span, length),
      key: at % 2 === 0 ? "bold" : "italic",
      value: true,
    })).filter((mark) => mark.from < mark.to),
  };
}

/**
 * A row written with `value`, saved, then edited `edits` times, and the cost of restoring the
 * save: its revision marked active and its value patched back, the collaborative fields diffed
 * against the row as it stands.
 */
async function restored(
  value: Row,
  edit: (step: number, before: Row) => Row,
  edits: number,
): Promise<Work> {
  const saves = new Saves();
  const id = await saves.mutation<string>("create", {});
  await saves.mutation("write", { id, value });
  const before = await saves.mutation<Row>("get", { id });
  const { revId } = await saves.mutation<{ revId: string }>("save", { id });
  for (let step = 0; step < edits; step += 1)
    await saves.mutation("write", { id, value: edit(step, before) });
  const { cost } = await saves.measure("restore", { id, revId });
  expect(await saves.mutation<Row>("get", { id })).toEqual(before);
  return cost;
}

const slack = { documentsRead: 16, bytesRead: 32_768, documentsWritten: 16, bytesWritten: 32_768 };

/**
 * Restoring a rich text writes back what differs: linear in the text's length and its marks,
 * which the value carries whole, never their product or square.
 */
test("a restore costs a rich text linearly in its length and its marks, as it scales", async () => {
  const scaling = new Scaling(
    [Scaling.linear("length", 400, 800), Scaling.linear("marks", 4, 12)],
    { slack },
  );
  await hegel.testAsync(async (tc) => {
    const span = tc.draw(gs.integers({ minValue: 1, maxValue: 8 }));
    await scaling.check(tc, async (shape: Shape) => {
      const length = shape["length"] ?? 0;
      const saved = content(length, shape["marks"] ?? 0, span);
      return await restored(
        { plan: { content: saved } },
        (step) => ({ plan: { content: { text: `${saved.text} edited ${step}`, marks: [] } } }),
        1,
      );
    });
  }, settings(3));
});

/**
 * Restoring a document's list and tree writes back what differs, linear in their items. A group
 * holds at most 256 commands, so the larger shape's 80 items, a few commands each, are written in
 * one.
 */
test("a restore costs a document's list and tree linearly in their items, as it scales", async () => {
  const scaling = new Scaling([Scaling.linear("items", 4, 8)], { slack });
  await hegel.testAsync(async (tc) => {
    const kind = tc.draw(gs.sampledFrom(["items", "nodes"] as const));
    await scaling.check(tc, async (shape: Shape) => {
      const count = shape["items"] ?? 0;
      const items = Array.from({ length: count }, (_, at) =>
        kind === "nodes" ? { label: `n${at}`, children: [] } : { label: `i${at}` },
      );
      // The edit relabels the first item it read, keeping every item's identity.
      return await restored(
        { plan: { [kind]: items } },
        (step, before) => ({
          plan: {
            [kind]: (record(before["plan"])?.[kind] as Row[]).map((item, at) =>
              at === 0 ? { ...item, label: `edited ${step}` } : item,
            ),
          },
        }),
        1,
      );
    });
  }, settings(3));
});

/**
 * Restoring costs what differs between the saved value and the row as it stands, whatever the
 * edits between them: the restore diffs against the field as it is, never its history.
 */
test("a restore costs the same however many edits came after the save, as it scales", async () => {
  const scaling = new Scaling([Scaling.constant("edits", 2, 6)], { slack });
  await hegel.testAsync(async (tc) => {
    const text = tc.draw(gs.text({ alphabet: "abc ", minSize: 1, maxSize: 64 }));
    await scaling.check(
      tc,
      async (shape: Shape) =>
        await restored(
          { t0: text },
          (step) => ({ t0: `${text}${step % 2 === 0 ? " x" : ""}` }),
          (shape["edits"] ?? 0) * 2,
        ),
    );
  }, settings(3));
});

/**
 * Restoring a row writes back each of its collaborative fields: linear in how many it holds, each
 * at the cost of what differs.
 */
test("a restore costs a row's collaborative fields linearly, as they scale", async () => {
  const scaling = new Scaling([Scaling.linear("fields", 1, 1)], { factor: 8, slack });
  await hegel.testAsync(async (tc) => {
    const text = tc.draw(gs.text({ alphabet: "abc ", minSize: 1, maxSize: 64 }));
    await scaling.check(tc, async (shape: Shape) => {
      const fields = shape["fields"] ?? 1;
      const row = (suffix: string): Row =>
        Object.fromEntries(
          Array.from({ length: fields }, (_, at) => [`t${at}`, `${text}${suffix}`]),
        );
      return await restored(row(""), () => row(" edited"), 1);
    });
  }, settings(3));
});
