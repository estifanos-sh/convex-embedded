import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { Edit } from "../../../src/component/merge/edit";
import { EmbeddedInvalidArgumentError } from "../../../src/lib/error";

import { Editor, type EditorPort } from "../../../src/merge/editor";
import { Token } from "../../../src/merge/token";
import { settings } from "../../testkit/merge/history";

const scope = { lineage: new Uint8Array(32).fill(7) };
const group = new Uint8Array(24).fill(5);

function editor(kind: "doc" | "text" = "doc") {
  const open = vi.fn<EditorPort["open"]>(async () => ({ group, scope }));
  const read = vi.fn(async (_request: unknown): Promise<never> => null as never);
  return { open, read, editor: new Editor(kind, { open, read: (request) => read(request) }) };
}

const raw = (ordinal: number) => Uint8Array.of(...group, ordinal);

test("an editor's verbs are one plan whose identities name its one group", async () => {
  const { open, editor: doc } = editor();
  const [text, sequence] = await Promise.all([doc.text(), doc.sequence()]);
  const assigned = await doc.assign({ key: "body", value: text });
  const written = await doc.text.insert({ target: text, at: { type: "start" }, text: "Draft" });
  const placed = await doc.sequence.insert({
    target: sequence,
    at: { type: "end" },
    value: "x",
  });

  expect(open).toHaveBeenCalledOnce();
  expect(doc.scope).toEqual({ group, scope });
  expect(text).toEqual({ id: Token.identity("container", scope, raw(0)), kind: "text" });
  expect(sequence).toEqual({ id: Token.identity("container", scope, raw(1)), kind: "sequence" });
  expect(assigned).toEqual(Token.identity("operation", scope, raw(2)));
  expect(written).toEqual({ id: Token.identity("operation", scope, raw(3)), scalarCount: 5 });
  expect(placed).toEqual({
    id: Token.identity("element", scope, raw(4)),
    positionId: Token.identity("position", scope, raw(4)),
  });
  const plan: { commands: { type: string }[] } = JSON.parse(doc.plan());
  expect(plan.commands.map((command) => command.type)).toEqual([
    "containerCreate",
    "containerCreate",
    "mapAssign",
    "textInsert",
    "sequenceInsert",
  ]);
});

test("an identity a verb returned targets and anchors a later verb as the plan's own", async () => {
  const { editor: text } = editor("text");
  const first = await text.insert({ at: { type: "start" }, text: "ab" });
  await text.insert({
    at: { type: "after", anchor: { operationId: first.id, scalarOffset: 1 } },
    text: "c",
  });
  const plan: unknown[] = JSON.parse(text.plan()).commands;
  expect(plan).toHaveLength(2);
  expect(JSON.stringify(plan[1])).toContain('"after"');
  expect(JSON.stringify(plan[1])).not.toContain(first.id.key);
});

test("an editor with no edit opens no group, and a refused verb stages nothing", async () => {
  const { open, editor: doc } = editor();
  expect(doc.empty).toBe(true);
  expect(open).not.toHaveBeenCalled();
  await expect(doc.add({ delta: 1n })).rejects.toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
  );
  await expect(
    doc.text.insert({ target: doc.root, at: { type: "start" }, text: "x" }),
  ).rejects.toThrow(expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }));
  expect(doc.empty).toBe(true);
});

test("locate reads the field through the port, and refuses a container this editor created", async () => {
  const { read, editor: doc } = editor();
  await doc.text.locate({ target: doc.root as never, index: 2 }).catch(() => undefined);
  const text = await doc.text();
  await expect(doc.text.locate({ target: text, index: 0 })).rejects.toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
  );
  const { read: textRead, editor: plain } = editor("text");
  await plain.locate({ index: 2 });
  expect(textRead).toHaveBeenCalledWith({
    address: { kind: "text", ref: null },
    method: "locate",
    args: { index: 2n },
  });
  expect(read).not.toHaveBeenCalledWith(expect.objectContaining({ args: { index: 0n } }));
});

test("one field's edits in one mutation hold at most the commands the device store authors", async () => {
  const { editor: doc } = editor();
  for (let index = 0; index < 256; index++) await doc.assign({ key: `k${index}`, value: index });
  await expect(doc.assign({ key: "over", value: 0 })).rejects.toMatchObject({
    code: "EMBEDDED_INVALID_ARGUMENT",
  });
  const plan: { commands: unknown[] } = JSON.parse(doc.plan());
  expect(plan.commands).toHaveLength(256);
});

/**
 * A retraction is bounded by the 65,536 scalars it may cover, never by its runs: a selection
 * typed a character at a time, one run per insertion, is retracted in one verb and one operation;
 * a selection of nothing is no retraction.
 */
test("a retraction of a selection of many runs is one verb and one operation", async () => {
  await hegel.testAsync(async (tc) => {
    const runs = tc.draw(gs.integers({ minValue: 4_097, maxValue: 8_192 }));
    const { editor: text } = editor("text");
    const scalars = Array.from({ length: runs }, (_, at) => {
      const operation = new Uint8Array(26).fill(0x33, 0, 16);
      new DataView(operation.buffer).setUint32(20, at);
      return {
        operationId: Token.identity("operation", scope, operation),
        scalarOffset: 0,
        count: 1,
      };
    });
    await expect(text.text.retract({ target: text.root, scalars: [] })).rejects.toBeInstanceOf(
      EmbeddedInvalidArgumentError,
    );
    await text.text.retract({ target: text.root, scalars });
    const operations = await Edit.compile(text.plan(), group, "text", scope, {
      last: () => Promise.reject(new Error("no order")),
      preceding: () => Promise.reject(new Error("no order")),
    });
    expect(operations).toHaveLength(1);
    expect(operations[0]?.type === "textRetract" ? operations[0].scalarIds.length : 0).toBe(runs);
  }, settings(8));
});
