import { encodeCommands } from "../../src/merge/commands";
import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexError } from "convex/values";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { Edit } from "../../src/component/merge/edit";
import { LEAF_BYTES } from "../../src/component/merge/tree";
import { unbase64 } from "../../src/lib/base64";
import { Editor } from "../../src/merge/editor";
import { ROOT, UNSCOPED_LINEAGE, encodeScalarText, type Frame } from "../../src/merge/frame";
import { compareBytes, concat } from "../../src/merge/identity";
import { encodeAuthored, type AuthoredOperation } from "../../src/merge/operation";
import { Token } from "../../src/merge/token";
import { Carried, DEVICES, Device } from "../testkit/carried";
import { ACTOR, OTHER, frame, groupId, operationId } from "../testkit/merge/group";
import { settings } from "../testkit/merge/history";
import { Scaling } from "../testkit/scaling";

vi.setConfig({ testTimeout: 600_000 });

// Scheduled folds and images run only when a case runs them, so what a cut stands on is drawn.
beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

/**
 * The Exactness law (AGENTS.md, Fields): a replay admits a carried group only as exactly the
 * group its handler's write compiles to against the cut the group's context names. Nothing is
 * taken as carried but the group's identity, counter and context: an insertion's or a move's
 * anchor, a mark's scalars, value and affinity are compiled from the plan like every other
 * operation, so a device cannot carry a group its handler would not write.
 */

type Item = { _id?: string; label: string };
type Node = { _id?: string; label: string; children: Node[] };
type Mark = { from: number; to: number; key: string; value: unknown };
type Plan = { items?: Item[]; nodes?: Node[]; content?: { text: string; marks: Mark[] } };

const LABELS = ["a", "b", "c", "d"];

/** Every node of a forest, parents before children. */
function flatten(nodes: readonly Node[]): Node[] {
  return nodes.flatMap((node) => [node, ...flatten(node.children)]);
}

/** The forest without `taken`, and `taken` itself. */
function detach(nodes: readonly Node[], taken: string): { rest: Node[]; node?: Node } {
  let node: Node | undefined;
  const walk = (level: readonly Node[]): Node[] =>
    level.flatMap((held) => {
      if (held._id === taken) {
        node = held;
        return [];
      }
      return [{ ...held, children: walk(held.children) }];
    });
  const rest = walk(nodes);
  return node === undefined ? { rest } : { rest, node };
}

/** `node` placed as the `index`th child of `parent` (`undefined` for the roots). */
function attach(nodes: Node[], node: Node, parent: string | undefined, index: number): Node[] {
  if (parent === undefined) return nodes.toSpliced(Math.min(index, nodes.length), 0, node);
  return nodes.map((held) =>
    held._id === parent
      ? {
          ...held,
          children: held.children.toSpliced(Math.min(index, held.children.length), 0, node),
        }
      : { ...held, children: attach(held.children, node, parent, index) },
  );
}

/** A drawn edit of the document as the device read it: inserts, moves, retractions and marks. */
function edit(tc: hegel.TestCase, read: Plan): Plan {
  const plan: Plan = structuredClone(read);
  // A document no write reached yet starts with something of every kind to move and mark.
  const items = plan.items ?? LABELS.map((label) => ({ label }));
  const nodes = plan.nodes ?? [
    { label: "a", children: [{ label: "b", children: [] }] },
    { label: "c", children: [] },
  ];
  const content = plan.content ?? { text: "abcd", marks: [] };
  for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 3 })); step > 0; step -= 1) {
    const at = (length: number) => tc.draw(gs.integers({ minValue: 0, maxValue: length }));
    switch (tc.draw(gs.sampledFrom(["item", "move", "node", "nest", "type", "mark"] as const))) {
      case "item":
        items.splice(at(items.length), 0, { label: tc.draw(gs.sampledFrom(LABELS)) });
        break;
      case "move": {
        if (items.length < 2) break;
        const [moved] = items.splice(at(items.length - 1), 1);
        if (moved !== undefined) items.splice(at(items.length), 0, moved);
        break;
      }
      case "node": {
        const all = flatten(nodes);
        const parent = all[at(all.length)]?._id;
        const fresh: Node = { label: tc.draw(gs.sampledFrom(LABELS)), children: [] };
        plan.nodes = attach(plan.nodes ?? nodes, fresh, parent, at(4));
        break;
      }
      case "nest": {
        const all = flatten(plan.nodes ?? nodes).filter((node) => node._id !== undefined);
        if (all.length === 0) break;
        const moved = all[at(all.length - 1)];
        if (moved?._id === undefined) break;
        const { rest, node } = detach(plan.nodes ?? nodes, moved._id);
        if (node === undefined) break;
        const targets = flatten(rest);
        const parent = targets[at(targets.length)]?._id;
        plan.nodes = attach(rest, node, parent, at(4));
        break;
      }
      case "type": {
        const scalars = Array.from(content.text);
        const index = at(scalars.length);
        scalars.splice(index, 0, ...Array.from(tc.draw(gs.sampledFrom(["x", "yz", "é"]))));
        // Marks keep their characters: those past the insertion shift with them.
        const shift = scalars.length - Array.from(content.text).length;
        content.marks = content.marks.map((mark) => ({
          ...mark,
          from: mark.from >= index ? mark.from + shift : mark.from,
          to: mark.to > index ? mark.to + shift : mark.to,
        }));
        content.text = scalars.join("");
        break;
      }
      case "mark": {
        const length = Array.from(content.text).length;
        if (length === 0) break;
        const from = at(length - 1);
        const to = from + 1 + at(length - from - 1);
        const value = tc.draw(gs.sampledFrom([true, "red", null] as const));
        content.marks =
          value === null
            ? content.marks.filter((mark) => mark.to <= from || mark.from >= to)
            : [...content.marks, { from, to, key: value === true ? "bold" : "color", value }];
        break;
      }
    }
  }
  return {
    items,
    nodes: plan.nodes ?? nodes,
    content,
  };
}

/**
 * One operation of `operations` changed where the device could have chosen otherwise: a mark's
 * scalars, value or affinity, an insertion's or a move's anchor. `undefined` when none of them is
 * a mark, a move or an anchored insertion.
 */
function tamper(
  tc: hegel.TestCase,
  operations: readonly AuthoredOperation[],
  group: Uint8Array,
  held: {
    readonly sequence: readonly Uint8Array[];
    readonly tree: readonly { readonly node: Uint8Array; readonly parent: Uint8Array | null }[];
  },
): { operations: AuthoredOperation[]; forged: AuthoredOperation["type"] } | undefined {
  const candidates = operations.flatMap((operation, index) =>
    [
      "textMarkAssign",
      "textMarkRetract",
      "sequenceMove",
      "treeMove",
      "sequenceInsert",
      "treeInsert",
      "textInsert",
    ].includes(operation.type)
      ? [index]
      : [],
  );
  if (candidates.length === 0) return undefined;
  const index = candidates[tc.draw(gs.integers({ minValue: 0, maxValue: candidates.length - 1 }))];
  if (index === undefined) return undefined;
  const operation = operations[index];
  if (operation === undefined) return undefined;
  // Another unit of the same container, placed by an earlier operation of the group or held at the
  // cut, which a forged anchor can name and still be admitted; else the start.
  const address = "address" in operation ? operation.address : null;
  const family = (type: string) => type.replace(/Insert|Move$/, "");
  const sibling = operations.findIndex(
    (other, at) =>
      at < index &&
      family(other.type) === family(operation.type) &&
      "after" in other &&
      same(other.address, address) &&
      (!("parent" in other) || !("parent" in operation) || same(other.parent, operation.parent)),
  );
  const placed = sibling === -1 ? null : concat(group, Uint8Array.of(sibling >> 8, sibling & 0xff));
  const unit =
    placed !== null && operation.type === "textInsert"
      ? concat(placed, Uint8Array.of(0, 0))
      : placed;
  const own =
    "elementId" in operation
      ? operation.elementId
      : "nodeId" in operation
        ? operation.nodeId
        : null;
  const others = [
    ...(unit === null ? [] : [unit]),
    ...(operation.type.startsWith("sequence")
      ? held.sequence
      : "parent" in operation
        ? held.tree.flatMap(({ node, parent }) => (same(parent, operation.parent) ? [node] : []))
        : []),
  ];
  const anchor = (after: Uint8Array | null) =>
    others.find(
      (other) =>
        (after === null || compareBytes(after, other) !== 0) &&
        (own === null || compareBytes(own, other) !== 0),
    ) ?? null;
  let forged: AuthoredOperation;
  switch (operation.type) {
    case "textMarkAssign":
    case "textMarkRetract": {
      const way = tc.draw(gs.sampledFrom(["affinity", "scalars", "value"] as const));
      if (way === "scalars" && operation.scalarIds.length > 1)
        forged = { ...operation, scalarIds: operation.scalarIds.slice(1) };
      else if (way === "value" && operation.type === "textMarkAssign")
        forged = { ...operation, value: { kind: "string", value: "forged" } };
      else forged = { ...operation, affinity: operation.affinity ^ 0b11 };
      break;
    }
    case "sequenceMove":
    case "sequenceInsert":
    case "treeMove":
    case "treeInsert":
    case "textInsert":
      forged = { ...operation, after: anchor(operation.after) };
      break;
    default:
      return undefined;
  }
  if (compareBytes(encodeAuthored(forged), encodeAuthored(operation)) === 0) return undefined;
  return { operations: operations.toSpliced(index, 1, forged), forged: forged.type };
}

/** Whether two optional identities are the same. */
function same(left: Uint8Array | null, right: Uint8Array | null): boolean {
  return left === null ? right === null : right !== null && compareBytes(left, right) === 0;
}

/** Every node of a forest the cut holds, with the parent it renders under. */
function siblings(
  nodes: readonly Node[],
  parent: Uint8Array | null,
): { node: Uint8Array; parent: Uint8Array | null }[] {
  return nodes.flatMap(({ _id, children }) =>
    identity(_id).flatMap((node) => [{ node, parent }, ...siblings(children, node)]),
  );
}

/** The operation identity an item's `_id` spells. */
function identity(id: string | undefined): Uint8Array[] {
  if (id === undefined) return [];
  const padded = id.replaceAll("-", "+").replaceAll("_", "/");
  return [unbase64(padded.padEnd(Math.ceil(padded.length / 4) * 4, "="))];
}

const refused = (error: unknown) =>
  error instanceof ConvexError &&
  (error.data as { code?: unknown }).code === "EMBEDDED_MERGE_EFFECT";

/** What a document renders, without the identities the engine assigned or its marks' runs. */
function rendered(value: unknown) {
  const plan = (value ?? {}) as Plan;
  const strip = (nodes: readonly Node[]): unknown[] =>
    nodes.map(({ label, children }) => ({ label, children: strip(children) }));
  return {
    items: (plan.items ?? []).map(({ label }) => label),
    nodes: strip(plan.nodes ?? []),
    text: plan.content?.text ?? "",
  };
}

/**
 * Two devices write one document through the app's own mutation, each from the cut its context
 * names, the other's groups racing it whenever it has not synced: lists with moves, trees with
 * moves, and a rich text with marks. Each carried group the handler's write compiles to applies;
 * the same group with one mark, move or anchor changed is refused `EMBEDDED_MERGE_EFFECT`, and
 * writes nothing.
 */
test("a carried group applies only as the group its write compiles to: marks, moves and anchors included", async () => {
  const forgeries = new Set<string>();
  await hegel.testAsync(async (tc) => {
    const app = new Carried();
    const { id, lineage } = await app.document();
    const devices = DEVICES.map((actor) => new Device(actor, lineage));
    const placed: Frame[] = [];
    for (let step = tc.draw(gs.integers({ minValue: 2, maxValue: 6 })); step > 0; step -= 1) {
      const device = devices[tc.draw(gs.integers({ minValue: 0, maxValue: devices.length - 1 }))];
      if (device === undefined) continue;
      const synced = tc.draw(gs.booleans());
      if (synced) device.see(placed);
      const probe = device.probe();
      const { cut } = await app.cut(id, probe);
      expect(cut.stale).toBeUndefined();
      const written = edit(tc, (cut.value ?? {}) as Plan);
      const honest = await app.author(probe, cut, written);
      if (honest.length === 0) continue;
      const forged = tamper(tc, honest, probe.groupId, {
        sequence: ((cut.value ?? {}) as Plan).items?.flatMap(({ _id }) => identity(_id)) ?? [],
        tree: siblings(((cut.value ?? {}) as Plan).nodes ?? [], null),
      });
      if (forged !== undefined) {
        forgeries.add(
          forged.forged.startsWith("textMark")
            ? "mark"
            : forged.forged.endsWith("Insert")
              ? "insertion"
              : forged.forged,
        );
        await expect(app.replay(id, written, device.frame(forged.operations))).rejects.toSatisfy(
          refused,
        );
      }
      const frame = device.frame(honest);
      await app.replay(id, written, frame);
      device.placed(frame);
      placed.push(frame);
      // A device that had seen every group placed wrote exactly the document it holds.
      if (synced) expect(rendered(await app.value(id))).toEqual(rendered(written));
    }
  }, settings(48));
  expect([...forgeries].toSorted()).toEqual(["insertion", "mark", "sequenceMove", "treeMove"]);
});

/**
 * The verifier takes no anchor from the carried group: an insertion placed before a scalar the
 * same group wrote compiles to the scalar before it, and a group naming any other is refused.
 */
test("verify compiles an insertion's anchor before a scalar its own group wrote, never taking it as carried", async () => {
  await hegel.testAsync(async (tc) => {
    const group = groupId(ACTOR, 0n);
    const scope = { lineage: UNSCOPED_LINEAGE };
    const editor = new Editor("text", {
      open: () => Promise.resolve({ group, scope }),
      read: () => Promise.reject(new Error("no reads")),
    });
    const text = tc.draw(gs.sampledFrom(["ab", "abc", "wxyz"]));
    const first = await editor.text.insert({ target: editor.root, at: { type: "start" }, text });
    const offset = tc.draw(gs.integers({ minValue: 1, maxValue: Array.from(text).length - 1 }));
    await editor.text.insert({
      target: editor.root,
      at: { type: "before", anchor: { operationId: first.id, scalarOffset: offset } },
      text: "q",
    });
    const plan = editor.plan();
    // Every anchor the plan names is its own, so compiling it reads no order.
    const unread = () => Promise.reject(new Error("no order"));
    const compiled = await Edit.compile(plan, group, "text", scope, {
      last: unread,
      preceding: unread,
    });
    const carried = (operations: readonly AuthoredOperation[]) => frame(ACTOR, 0n, [], operations);
    expect(await Edit.verify(plan, carried(compiled), "text")).toBe(true);
    const forgedAt = tc.draw(gs.integers({ minValue: 0, maxValue: Array.from(text).length - 1 }));
    const second = compiled[1];
    if (second?.type !== "textInsert") return expect.unreachable("the second insertion");
    const anchor = concat(group, Uint8Array.of(0, 0, forgedAt >> 8, forgedAt & 0xff));
    if (second.after !== null && compareBytes(second.after, anchor) === 0) return;
    const forged = compiled.toSpliced(1, 1, { ...second, after: anchor });
    expect(await Edit.verify(plan, carried(forged), "text")).toBe(false);
  }, settings(24));
});

/**
 * An edit reads the field's order only for what its plan does not name itself: a text's end is
 * read once, at the first insertion placed there, and stands for the end the plan's earlier
 * insertions left, as a model that tracks the end through every insertion has it. A plan that
 * names every anchor reads nothing, so a replay's verify compiles it without the order.
 */
test("an edit reads a container's end only for an insertion at it, the plan's earlier ones applied", async () => {
  await hegel.testAsync(async (tc) => {
    const group = groupId(ACTOR, 0n);
    const scope = { lineage: UNSCOPED_LINEAGE };
    const editor = new Editor("text", {
      open: () => Promise.resolve({ group, scope }),
      read: () => Promise.reject(new Error("no reads")),
    });
    const held = tc.draw(gs.booleans())
      ? concat(operationId(OTHER, 0n, 0), Uint8Array.of(0, 3))
      : null;
    const written: { id: Inserted; ordinal: number; scalars: number }[] = [];
    const expected: (Uint8Array | null)[] = [];
    let end = held;
    let ends = 0;
    for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 6 })); step > 0; step -= 1) {
      const text = tc.draw(gs.sampledFrom(["a", "bc", "def"]));
      const way = tc.draw(gs.sampledFrom(["start", "end", "after"] as const));
      const earlier =
        written.length === 0
          ? undefined
          : written[tc.draw(gs.integers({ minValue: 0, maxValue: written.length - 1 }))];
      let after: Uint8Array | null;
      let at: Parameters<Editor["text"]["insert"]>[0]["at"];
      if (way === "after" && earlier !== undefined) {
        const offset = tc.draw(gs.integers({ minValue: 0, maxValue: earlier.scalars - 1 }));
        at = { type: "after", anchor: { operationId: earlier.id, scalarOffset: offset } };
        after = concat(
          operationId(ACTOR, 0n, earlier.ordinal),
          Uint8Array.of(offset >> 8, offset & 0xff),
        );
      } else if (way === "end") {
        at = { type: "end" };
        after = end;
        ends += 1;
      } else {
        at = { type: "start" };
        after = null;
      }
      const ordinal = expected.length;
      const inserted = await editor.text.insert({ target: editor.root, at, text });
      written.push({ id: inserted.id, ordinal, scalars: text.length });
      expected.push(after);
      const last = concat(operationId(ACTOR, 0n, ordinal), Uint8Array.of(0, text.length - 1));
      if (end === null ? after === null : after !== null && compareBytes(after, end) === 0)
        end = last;
    }
    let reads = 0;
    const compiled = await Edit.compile(editor.plan(), group, "text", scope, {
      last: (container) => {
        reads += 1;
        expect(container).toBe(ROOT);
        return Promise.resolve(held === null ? null : encodeScalarText(held));
      },
      preceding: () => Promise.reject(new Error("no item precedes another here")),
    });
    expect(reads).toBe(ends === 0 ? 0 : 1);
    expect(
      compiled.map((operation) => ("after" in operation ? operation.after : undefined)),
    ).toEqual(expected);
    const verified = Edit.verify(editor.plan(), frame(ACTOR, 0n, [], compiled), "text");
    if (ends === 0) expect(await verified).toBe(true);
    else await expect(verified).rejects.toSatisfy((error) => coded(error, "EMBEDDED_INVARIANT"));
  }, settings(48));
});

/**
 * A plan the deployment cannot compile is not the carried group: verify answers false, never
 * the error. A tree's end is never read from the order: an insertion at the end of a tree the
 * plan did not create is a hosted edit the deployment refuses as unsupported.
 */
test("verify refuses a plan that does not compile, and an edit never reads a tree's end", async () => {
  const scope = { lineage: UNSCOPED_LINEAGE };
  const group = groupId(ACTOR, 0n);
  const inserted = frame(
    ACTOR,
    0n,
    [],
    [{ type: "textInsert", address: null, after: null, text: new TextEncoder().encode("a") }],
  );
  expect(
    await Edit.verify(
      encodeCommands({ commands: [{ type: "containerCreate", kind: "text" }] }),
      inserted,
      "text",
    ),
  ).toBe(false);
  const tree = Token.identity("container", scope, operationId(OTHER, 0n, 0));
  const plan = encodeCommands({
    commands: [
      {
        type: "treeInsert",
        target: { type: "external", token: { bytes: new Uint8Array(tree.bytes), key: tree.key } },
        anchor: { type: "end" },
        value: { type: "null" },
      },
    ],
  });
  const unread = () => Promise.reject(new Error("a tree's end is never read"));
  await expect(
    Edit.compile(plan, group, "map", scope, { last: unread, preceding: unread }),
  ).rejects.toSatisfy((error) => coded(error, "EMBEDDED_UNSUPPORTED"));
});

type Inserted = Awaited<ReturnType<Editor["text"]["insert"]>>["id"];

const coded = (error: unknown, code: string) =>
  error instanceof ConvexError && (error.data as { code?: unknown }).code === code;

/** A replay of one more mark on a rich text after `history` edits, over `marks` marks. */
async function marked(history: number, marks: number) {
  const app = new Carried();
  const { id, lineage } = await app.document();
  const [actor] = DEVICES;
  const device = new Device(actor, lineage);
  const write = async (plan: Plan) => {
    const probe = device.probe();
    const { cut, cost: read } = await app.cut(id, probe);
    const frame = device.frame(await app.author(probe, cut, plan));
    const replayed = await app.replay(id, plan, frame);
    device.placed(frame);
    await app.settle();
    return { cut: read, replay: replayed };
  };
  const text = "m".repeat(2 * marks + 2);
  const content = { text, marks: [] as Mark[] };
  await write({ content });
  for (let at = 0; at < history; at += 1)
    await write({ content: { ...content, text: at % 2 === 0 ? `${text}h` : text } });
  content.marks = Array.from({ length: marks }, (_, at) => ({
    from: 2 * at,
    to: 2 * at + 1,
    key: "bold",
    value: true,
  }));
  await write({ content });
  return await write({
    content: {
      ...content,
      marks: [...content.marks, { from: 2 * marks, to: 2 * marks + 1, key: "color", value: "red" }],
    },
  });
}

/**
 * Verifying a replay costs what its write touches times a logarithmic factor: one more mark costs
 * the same after ten times the history, and no more than in proportion over ten times the marks
 * the handler holds and writes whole.
 */
test("a marked replay's verify costs what it touches, flat in history and linear in marks", async () => {
  // Every other round of history leaves a retracted scalar in the text's order, about 32 to an
  // order page, so the history starts past a page of them, and under ten times as many the cut's
  // walk of the order and of the values may each sit a level deeper: a leaf more of each. The
  // whole replay (the cut, the push that applies the group and the row's copy) is counted in
  // queries and documents, as `history.ts` counts a push.
  const scaling = new Scaling([Scaling.flat("history", 64, 96), Scaling.linear("marks", 1, 4)], {
    slack: { queries: 4, documentsRead: 4, bytesRead: 2 * LEAF_BYTES },
  });
  await scaling.run(3, async ({ history = 0, marks = 0 }) => {
    const cost = await marked(history, marks);
    console.log(JSON.stringify({ history, marks, cost }));
    const { queries, documentsRead, documentsWritten } = cost.replay;
    return {
      ...Scaling.named("cut", cost.cut),
      ...Scaling.named("replay", { queries, documentsRead, documentsWritten }),
    };
  });
});
