import { expect, test, vi } from "vitest";

import { Field } from "../../../src/runtime/field";
import type { Execution as BindingFieldExecution, NativeMerge } from "../../../src/storage/native";
import { surface } from "../../testkit/native";

const token = (byte: number, key: string) => ({ bytes: Uint8Array.of(byte).buffer, key });
const wireToken = (byte: number, key: string) => ({ bytes: Uint8Array.of(byte), key });
const address = { table: "documents", rowId: "documents:1", field: "body", kind: "doc" } as const;

async function field() {
  const author = vi.fn<NativeMerge["fieldAuthor"]>();
  const value = await Field.open<unknown, "map">(
    surface({
      fieldAuthor: author,
      fieldRead: async () => "null",
      manifestRead: async () => ({ epoch: 1, version: 1 }),
    }),
    address,
    async () => undefined,
  );
  return { author, value };
}

test("group execution is one atomic plan with copied receipt identities", async () => {
  const { author, value } = await field();
  const executed: BindingFieldExecution = {
    groupId: wireToken(3, "cg_group"),
    result: JSON.stringify({
      text: { bytes: [4], key: "cc_text" },
      write: { bytes: [5], key: "ci_write" },
    }),
    update: Uint8Array.of(9),
  };
  author.mockResolvedValue(executed);
  const receipt = await value.author((group) => {
    const text = group.text();
    group.map.assign({ target: group.root, key: "body", value: text });
    const write = group.text.insert({ target: text, at: { type: "start" }, text: "Draft" });
    return { text, write: write.id };
  });
  expect(author).toHaveBeenCalledOnce();
  expect(receipt).toEqual({
    id: token(3, "cg_group"),
    result: { text: token(4, "cc_text"), write: token(5, "ci_write") },
  });
  const plan: { commands: { type: string }[] } = JSON.parse(author.mock.calls[0]![1]);
  expect(plan.commands.map((command) => command.type)).toEqual([
    "containerCreate",
    "mapAssign",
    "textInsert",
  ]);
});

test("callback and execute failures produce no second native call", async () => {
  const { author, value } = await field();
  await expect(
    value.author(() => {
      throw new Error("cancel");
    }),
  ).rejects.toThrow("cancel");
  expect(author).not.toHaveBeenCalled();
  author.mockRejectedValue(new Error("reject"));
  await expect(
    value.author((group) => {
      group.map.assign({ target: group.root, key: "x", value: null });
      return null;
    }),
  ).rejects.toThrow("reject");
  expect(author).toHaveBeenCalledOnce();
  expect(value.status.get().error).toEqual({ message: "reject" });
});
