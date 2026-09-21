import { expect, test, vi } from "vitest";

import { Field, type FieldBackend } from "../../../src/merge/binding";
import type { PlanCommands, PlanExecution } from "../../../src/merge/plan";

const token = (byte: number, key: string) => ({ bytes: Uint8Array.of(byte).buffer, key });

function backend() {
  const execute = vi.fn<(plan: PlanCommands) => Promise<PlanExecution>>();
  const value = {
    execute,
    read: () => Promise.reject(new Error("no reads")),
    changes: () => Promise.reject(new Error("no changes")),
    cursor: () => Promise.reject(new Error("no cursor")),
    visibility: async () => ({ id: token(1, "cg_group"), operationId: token(2, "ci_visibility") }),
    status: () => ({ lifecycle: "ready" as const, draft: false, error: null }),
    subscribe: () => () => undefined,
    flush: async () => undefined,
    close: async () => undefined,
  } satisfies FieldBackend;
  return { execute, value };
}

test("group execution is one atomic plan with copied receipt identities", async () => {
  const { execute, value } = backend();
  execute.mockResolvedValue({
    id: token(3, "cg_group"),
    result: { text: token(4, "cc_text"), write: token(5, "ci_write") },
  });
  const field = new Field(value, "map");
  const receipt = await field.author((group) => {
    const text = group.text();
    group.map.assign({ target: group.root, key: "body", value: text });
    const write = group.text.insert({ target: text, at: { type: "start" }, text: "Draft" });
    return { text, write: write.id };
  });
  expect(execute).toHaveBeenCalledOnce();
  expect(receipt).toEqual({
    id: token(3, "cg_group"),
    result: { text: token(4, "cc_text"), write: token(5, "ci_write") },
  });
  const [plan] = execute.mock.calls[0]!;
  expect(plan.commands.map((command) => command.type)).toEqual([
    "containerCreate",
    "mapAssign",
    "textInsert",
  ]);
});

test("callback and execute failures produce no second native call", async () => {
  const { execute, value } = backend();
  const field = new Field(value, "map");
  await expect(
    field.author(() => {
      throw new Error("cancel");
    }),
  ).rejects.toThrow("cancel");
  expect(execute).not.toHaveBeenCalled();
  execute.mockRejectedValue(new Error("reject"));
  await expect(
    field.author((group) => {
      group.map.assign({ target: group.root, key: "x", value: null });
      return null;
    }),
  ).rejects.toThrow("reject");
  expect(execute).toHaveBeenCalledOnce();
});
