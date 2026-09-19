import { expect, test, vi } from "vitest";

import { bindField, type FieldBackend } from "../../../src/merge/binding";
import { createPlanGroup, type Plan, type PlanExecution } from "../../../src/merge/plan";

declare const planSymbol: unique symbol;

type Token = { readonly bytes: ArrayBuffer; readonly key: string };
type Symbol<Tag extends string> = { readonly [planSymbol]: Tag };
type PlanContainer<Kind extends "map" | "text" | "sequence" | "tree"> = Symbol<`container:${Kind}`>;
type PlanTextWrite = Symbol<"text-write">;
type PlanNode = Symbol<"tree-node">;
type PlanPlacement = Symbol<"tree-placement">;
type PlanSequencePlacement = Symbol<"sequence-placement">;
type Scalar = { readonly operationId: Token | PlanTextWrite; readonly scalarOffset: number };
type TextAt =
  | { readonly type: "start" }
  | { readonly type: "end" }
  | { readonly type: "before" | "after"; readonly anchor: Scalar };
type TreeAt =
  | { readonly type: "start" }
  | { readonly type: "end" }
  | {
      readonly type: "before" | "after";
      readonly anchor: Token | PlanPlacement;
    };
type SequenceAt =
  | { readonly type: "start" }
  | { readonly type: "end" }
  | {
      readonly type: "before" | "after";
      readonly anchor: Token | PlanSequencePlacement;
    };
type PlanValue =
  | string
  | boolean
  | bigint
  | Token
  | PlanContainer<"map" | "text" | "sequence" | "tree">;
type PlanResult =
  | string
  | number
  | boolean
  | null
  | Token
  | Symbol<string>
  | readonly PlanResult[]
  | { readonly [key: string]: PlanResult };
type Resolve<Value> =
  Value extends Symbol<string>
    ? Token
    : Value extends readonly (infer Item)[]
      ? readonly Resolve<Item>[]
      : Value extends object
        ? { readonly [Key in keyof Value]: Resolve<Value[Key]> }
        : Value;

interface PlannedGroup {
  readonly root: PlanContainer<"map">;
  readonly container: {
    create<Kind extends "map" | "text" | "sequence" | "tree">(kind: Kind): PlanContainer<Kind>;
  };
  readonly map: {
    assign(args: {
      target: PlanContainer<"map">;
      key: string;
      value: PlanValue;
    }): Symbol<"operation">;
  };
  readonly text: {
    insert(args: { target: PlanContainer<"text">; at: TextAt; text: string }): {
      readonly id: PlanTextWrite;
      readonly scalarCount: number;
    };
    readonly mark: {
      assign(args: {
        target: PlanContainer<"text">;
        scalarIds: readonly Scalar[];
        key: string;
        value: PlanValue;
        affinity: { start: "fixed" | "expand"; end: "fixed" | "expand" };
      }): Symbol<"operation">;
    };
  };
  readonly sequence: {
    insert(args: { target: PlanContainer<"sequence">; at: SequenceAt; value: PlanValue }): {
      readonly positionId: PlanSequencePlacement;
    };
  };
  readonly tree: {
    insert(args: {
      target: PlanContainer<"tree">;
      parent: Token | PlanNode | null;
      at: TreeAt;
      value: PlanValue;
    }): { readonly id: PlanNode; readonly positionId: PlanPlacement };
  };
}

interface PlannedField {
  readonly group: {
    create<Result extends PlanResult>(
      build: (group: PlannedGroup) => Result,
    ): Promise<{ readonly id: Token; readonly result: Resolve<Result> }>;
  };
}

type Execute = (plan: Plan) => Promise<PlanExecution>;

const token = (byte: number): Token => ({
  bytes: Uint8Array.of(byte).buffer,
  key: `token-${byte}`,
});

function fixture() {
  const execute = vi.fn<Execute>();
  const loadMainAuthorWasm = vi.fn();
  const backend = {
    epoch: () => 1n,
    read: () => Promise.reject(new Error("read is unavailable in author-plan tests")),
    changes: () => Promise.reject(new Error("changes are unavailable in author-plan tests")),
    visibility: () => Promise.reject(new Error("visibility is unavailable in author-plan tests")),
    refusal: {
      get: () => Promise.reject(new Error("refusal is unavailable in author-plan tests")),
      list: () => Promise.reject(new Error("refusal is unavailable in author-plan tests")),
      remove: () => Promise.reject(new Error("refusal is unavailable in author-plan tests")),
    },
    status: () => ({ lifecycle: "ready" as const, dirty: false, error: null, refused: 0 }),
    subscribe: () => () => undefined,
    flush: async () => undefined,
    close: async () => undefined,
    execute,
    loadMainAuthorWasm,
  } satisfies FieldBackend & { execute: Execute; loadMainAuthorWasm: () => unknown };
  return {
    execute,
    loadMainAuthorWasm,
    field: bindField(backend, "map") as unknown as PlannedField,
  };
}

test("planned group builder is synchronous, scoped, and executes exactly once after it returns", async () => {
  const f = fixture();
  let returned = false;
  f.execute.mockImplementation(async () => {
    expect(returned).toBe(true);
    return {
      id: token(1),
      result: { body: token(2), write: token(3) },
    };
  });

  const result = await f.field.group.create((group) => {
    const body = group.container.create("text");
    group.map.assign({ target: group.root, key: "body", value: body });
    const write = group.text.insert({ target: body, at: { type: "start" }, text: "Draft" });
    returned = true;
    return { body, write: write.id };
  });

  expect(f.execute).toHaveBeenCalledOnce();
  expect(f.loadMainAuthorWasm).not.toHaveBeenCalled();
  expect(result).toEqual({ id: token(1), result: { body: token(2), write: token(3) } });
  const [plan] = f.execute.mock.calls[0]!;
  expect(JSON.stringify(plan)).not.toContain('"group"');
  expect(plan).toHaveProperty("commands");
  expect(plan).not.toHaveProperty("operations");
});

test("plan symbols are private until execute resolves the returned result", async () => {
  const f = fixture();
  f.execute.mockResolvedValue({ id: token(4), result: { id: token(5) } });
  let symbol!: Symbol<"operation">;

  const result = await f.field.group.create((group) => {
    symbol = group.map.assign({ target: group.root, key: "title", value: "Draft" });
    expect(symbol).not.toHaveProperty("bytes");
    expect(symbol).not.toHaveProperty("key");
    return { id: symbol };
  });

  expect(result.result.id).toEqual(token(5));
  expect(result.result.id).not.toBe(symbol);
});

test("a callback throw issues no execute or author lifecycle call", async () => {
  const f = fixture();

  await expect(
    f.field.group.create(() => {
      throw new Error("cancel plan");
    }),
  ).rejects.toThrow("cancel plan");

  expect(f.execute).not.toHaveBeenCalled();
  expect(f.loadMainAuthorWasm).not.toHaveBeenCalled();
});

test("an execute rejection returns no receipt and does not retry native authoring", async () => {
  const f = fixture();
  f.execute.mockRejectedValue(new Error("storage rejected plan"));

  await expect(
    f.field.group.create((group) => {
      group.map.assign({ target: group.root, key: "title", value: "Draft" });
      return null;
    }),
  ).rejects.toThrow("storage rejected plan");

  expect(f.execute).toHaveBeenCalledOnce();
  expect(f.loadMainAuthorWasm).not.toHaveBeenCalled();
});

test("symbols cannot cross plan callbacks and Unicode text uses scalar offsets", () => {
  const first = createPlanGroup("map");
  const text = first.group.container.create("text");
  const second = createPlanGroup("map");

  expect(() =>
    second.group.map.assign({ target: second.group.root, key: "body", value: text }),
  ).toThrow("Plan value is not a symbol");
  const unicode = createPlanGroup("text");
  expect(
    unicode.group.text.insert({ target: unicode.group.root, at: { type: "start" }, text: "A🧪" })
      .scalarCount,
  ).toBe(2);
});

test("text and tree writes use exact relative anchors, never numeric capture", async () => {
  const f = fixture();
  const scalar = { operationId: token(6), scalarOffset: 1 } as const;
  const parent = token(7);
  const siblingPlacement = token(8);
  f.execute.mockResolvedValue({
    id: token(9),
    result: { text: token(10), node: token(11), placement: token(12) },
  });

  await f.field.group.create((group) => {
    const text = group.container.create("text");
    const sequence = group.container.create("sequence");
    const tree = group.container.create("tree");
    const inserted = group.text.insert({
      target: text,
      at: { type: "after", anchor: scalar },
      text: "x",
    });
    group.text.mark.assign({
      target: text,
      scalarIds: [{ operationId: inserted.id, scalarOffset: 0 }],
      key: "bold",
      value: true,
      affinity: { start: "fixed", end: "expand" },
    });
    group.sequence.insert({
      target: sequence,
      at: { type: "after", anchor: siblingPlacement },
      value: "cell",
    });
    const node = group.tree.insert({
      target: tree,
      parent,
      at: { type: "before", anchor: siblingPlacement },
      value: "row",
    });
    return { text, node: node.id, placement: node.positionId };
  });

  expect(f.execute).toHaveBeenCalledOnce();
  const [plan] = f.execute.mock.calls[0]!;
  expect(plan.commands.map((command) => command.type)).toEqual([
    "containerCreate",
    "containerCreate",
    "containerCreate",
    "textInsert",
    "textMarkAssign",
    "sequenceInsert",
    "treeInsert",
  ]);
  expect(plan.commands[3]).toMatchObject({
    type: "textInsert",
    anchor: { type: "after", ref: { type: "externalScalar" } },
    text: "x",
  });
  expect(plan.commands[5]).toMatchObject({
    type: "sequenceInsert",
    anchor: { type: "after", ref: { type: "external", token: { bytes: [8], key: "token-8" } } },
  });
  expect(plan.commands[6]).toMatchObject({
    type: "treeInsert",
    parent: { type: "external", token: { bytes: [7], key: "token-7" } },
    anchor: { type: "before", ref: { type: "external", token: { bytes: [8], key: "token-8" } } },
  });
  expect(JSON.stringify(plan)).not.toContain("capture");
  expect(JSON.stringify(plan)).not.toContain("index");
});

test("uses a moved placement as a later sequence and tree anchor", () => {
  const planner = createPlanGroup("map");
  const sequence = planner.group.container.create("sequence");
  const first = planner.group.sequence.insert({
    target: sequence,
    at: { type: "start" },
    value: "first",
  });
  const moved = planner.group.sequence.move({
    target: sequence,
    element: first.id,
    at: { type: "end" },
  });
  const afterMove = planner.group.sequence.insert({
    target: sequence,
    at: { type: "after", anchor: moved.positionId },
    value: "after",
  });
  const tree = planner.group.container.create("tree");
  const node = planner.group.tree.insert({
    target: tree,
    parent: null,
    at: { type: "start" },
    value: "first",
  });
  const movedNode = planner.group.tree.move({
    target: tree,
    node: node.id,
    parent: null,
    at: { type: "end" },
  });
  const afterMovedNode = planner.group.tree.insert({
    target: tree,
    parent: null,
    at: { type: "after", anchor: movedNode.positionId },
    value: "after",
  });

  expect(planner.plan({ moved, afterMove, movedNode, afterMovedNode })).toMatchObject({
    commands: [
      { type: "containerCreate", slot: 0, kind: "sequence" },
      { type: "sequenceInsert", slot: 1 },
      { type: "sequenceMove", slot: 2 },
      {
        type: "sequenceInsert",
        slot: 3,
        anchor: { type: "after", ref: { type: "slot", slot: 2, output: "position" } },
      },
      { type: "containerCreate", slot: 4, kind: "tree" },
      { type: "treeInsert", slot: 5 },
      { type: "treeMove", slot: 6 },
      {
        type: "treeInsert",
        slot: 7,
        anchor: { type: "after", ref: { type: "slot", slot: 6, output: "position" } },
      },
    ],
  });
});

test("emits the Rust command-plan fixture with dense slots and tagged values", () => {
  const planner = createPlanGroup("map");
  const register = planner.group.container.create("register");
  const count = planner.group.container.create("count");
  const set = planner.group.container.create("set");
  const sequence = planner.group.container.create("sequence");
  const text = planner.group.container.create("text");
  const tree = planner.group.container.create("tree");
  const registerWrite = planner.group.register.assign({ target: register, value: 9n });
  const countWrite = planner.group.count.add({ target: count, delta: -2n });
  const setAdd = planner.group.set.add({ target: set, value: Uint8Array.of(1, 2).buffer });
  const setRetract = planner.group.set.retract({ target: set, value: "member" });
  const mapAssign = planner.group.map.assign({
    target: planner.group.root,
    key: "ratio",
    value: 1.5,
  });
  const mapRetract = planner.group.map.retract({ target: planner.group.root, key: "obsolete" });
  const element = planner.group.sequence.insert({
    target: sequence,
    at: { type: "start" },
    value: "first",
  });
  const sequenceMove = planner.group.sequence.move({
    target: sequence,
    element: element.id,
    at: { type: "after", anchor: element.positionId },
  });
  const sequenceRetract = planner.group.sequence.retract({ target: sequence, element: element.id });
  const node = planner.group.tree.insert({
    target: tree,
    parent: null,
    at: { type: "end" },
    value: "row",
  });
  const treeMove = planner.group.tree.move({
    target: tree,
    node: node.id,
    parent: null,
    at: { type: "before", anchor: node.positionId },
  });
  const treeRetract = planner.group.tree.retract({ target: tree, node: node.id });
  const write = planner.group.text.insert({ target: text, at: { type: "start" }, text: "x" });
  const scalar = { operationId: write.id, scalarOffset: 0 } as const;
  const textRetract = planner.group.text.retract({ target: text, scalarIds: [scalar] });
  const markAssign = planner.group.text.mark.assign({
    target: text,
    scalarIds: [scalar],
    key: "bold",
    value: true,
    affinity: { start: "fixed", end: "expand" },
  });
  const markRetract = planner.group.text.mark.retract({
    target: text,
    scalarIds: [scalar],
    key: "bold",
    affinity: { start: "expand", end: "fixed" },
  });

  expect(
    planner.plan({
      register,
      registerWrite,
      countWrite,
      setAdd,
      setRetract,
      mapAssign,
      mapRetract,
      element: element.id,
      position: element.positionId,
      sequenceMove,
      sequenceRetract,
      node: node.id,
      treeMove,
      treeRetract,
      write: write.id,
      textRetract,
      markAssign,
      markRetract,
    }),
  ).toEqual({
    commands: [
      { type: "containerCreate", slot: 0, kind: "register" },
      { type: "containerCreate", slot: 1, kind: "count" },
      { type: "containerCreate", slot: 2, kind: "set" },
      { type: "containerCreate", slot: 3, kind: "sequence" },
      { type: "containerCreate", slot: 4, kind: "text" },
      { type: "containerCreate", slot: 5, kind: "tree" },
      {
        type: "registerAssign",
        slot: 6,
        target: { type: "slot", slot: 0 },
        value: { type: "integer", value: "9" },
      },
      { type: "countAdd", slot: 7, target: { type: "slot", slot: 1 }, delta: "-2" },
      {
        type: "setAdd",
        slot: 8,
        target: { type: "slot", slot: 2 },
        value: { type: "bytes", base64: "AQI=" },
      },
      {
        type: "setRetract",
        slot: 9,
        target: { type: "slot", slot: 2 },
        value: { type: "string", value: "member" },
      },
      {
        type: "mapAssign",
        slot: 10,
        target: { type: "root" },
        key: "ratio",
        value: { type: "float", bits: "3ff8000000000000" },
      },
      { type: "mapRetract", slot: 11, target: { type: "root" }, key: "obsolete" },
      {
        type: "sequenceInsert",
        slot: 12,
        target: { type: "slot", slot: 3 },
        anchor: { type: "start" },
        value: { type: "string", value: "first" },
      },
      {
        type: "sequenceMove",
        slot: 13,
        target: { type: "slot", slot: 3 },
        element: { type: "slot", slot: 12, output: "element" },
        anchor: { type: "after", ref: { type: "slot", slot: 12, output: "position" } },
      },
      {
        type: "sequenceRetract",
        slot: 14,
        target: { type: "slot", slot: 3 },
        element: { type: "slot", slot: 12, output: "element" },
      },
      {
        type: "treeInsert",
        slot: 15,
        target: { type: "slot", slot: 5 },
        parent: null,
        anchor: { type: "end" },
        value: { type: "string", value: "row" },
      },
      {
        type: "treeMove",
        slot: 16,
        target: { type: "slot", slot: 5 },
        node: { type: "slot", slot: 15, output: "node" },
        parent: null,
        anchor: { type: "before", ref: { type: "slot", slot: 15, output: "position" } },
      },
      {
        type: "treeRetract",
        slot: 17,
        target: { type: "slot", slot: 5 },
        node: { type: "slot", slot: 15, output: "node" },
      },
      {
        type: "textInsert",
        slot: 18,
        target: { type: "slot", slot: 4 },
        anchor: { type: "start" },
        text: "x",
      },
      {
        type: "textRetract",
        slot: 19,
        target: { type: "slot", slot: 4 },
        scalars: [{ type: "slot", slot: 18, output: "scalar", scalarOffset: 0 }],
      },
      {
        type: "textMarkAssign",
        slot: 20,
        target: { type: "slot", slot: 4 },
        scalars: [{ type: "slot", slot: 18, output: "scalar", scalarOffset: 0 }],
        key: "bold",
        value: { type: "boolean", value: true },
        affinity: { start: "fixed", end: "expand" },
      },
      {
        type: "textMarkRetract",
        slot: 21,
        target: { type: "slot", slot: 4 },
        scalars: [{ type: "slot", slot: 18, output: "scalar", scalarOffset: 0 }],
        key: "bold",
        affinity: { start: "expand", end: "fixed" },
      },
    ],
    result: {
      type: "object",
      entries: [
        { key: "register", value: { type: "slot", slot: 0, output: "container" } },
        { key: "registerWrite", value: { type: "slot", slot: 6, output: "operation" } },
        { key: "countWrite", value: { type: "slot", slot: 7, output: "operation" } },
        { key: "setAdd", value: { type: "slot", slot: 8, output: "operation" } },
        { key: "setRetract", value: { type: "slot", slot: 9, output: "operation" } },
        { key: "mapAssign", value: { type: "slot", slot: 10, output: "operation" } },
        { key: "mapRetract", value: { type: "slot", slot: 11, output: "operation" } },
        { key: "element", value: { type: "slot", slot: 12, output: "element" } },
        { key: "position", value: { type: "slot", slot: 12, output: "position" } },
        {
          key: "sequenceMove",
          value: {
            type: "object",
            entries: [
              { key: "id", value: { type: "slot", slot: 13, output: "element" } },
              { key: "positionId", value: { type: "slot", slot: 13, output: "position" } },
            ],
          },
        },
        { key: "sequenceRetract", value: { type: "slot", slot: 14, output: "operation" } },
        { key: "node", value: { type: "slot", slot: 15, output: "node" } },
        {
          key: "treeMove",
          value: {
            type: "object",
            entries: [
              { key: "id", value: { type: "slot", slot: 16, output: "node" } },
              { key: "positionId", value: { type: "slot", slot: 16, output: "position" } },
            ],
          },
        },
        { key: "treeRetract", value: { type: "slot", slot: 17, output: "operation" } },
        { key: "write", value: { type: "slot", slot: 18, output: "operation" } },
        { key: "textRetract", value: { type: "slot", slot: 19, output: "operation" } },
        { key: "markAssign", value: { type: "slot", slot: 20, output: "operation" } },
        { key: "markRetract", value: { type: "slot", slot: 21, output: "operation" } },
      ],
    },
  });
});
