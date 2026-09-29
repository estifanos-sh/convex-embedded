import { BlockNoteEditor } from "@blocknote/core";
import { expect, test } from "vitest";
import { createEditorField } from "./editor.fixture";
import {
  authorEditorTransaction,
  editorTransactionAuthors,
  editorTransactionBlocks,
  editorTransactionSteps,
  editorTransactionTextTargets,
} from "../src/lib/editor";
import { openEditorBinding, readEditor } from "./testkit/editor";

function port() {
  let editor: any;
  return {
    replace(document: any) {
      editor = BlockNoteEditor.create({ initialContent: document });
      return editor.prosemirrorState.doc;
    },
    editor: () => editor,
  };
}

function table(editor: any) {
  let result: { node: any; position: number } | undefined;
  editor.prosemirrorState.doc.descendants((node: any, position: number) => {
    if (node.type.name === "table") result = { node, position };
  });
  if (!result) throw new Error("Missing table");
  return result;
}

function replaceTable(editor: any, rows: any[]) {
  const current = table(editor);
  const next = current.node.type.create(current.node.attrs, rows);
  return editor.prosemirrorState.tr.replaceWith(
    current.position,
    current.position + current.node.nodeSize,
    next,
  );
}

async function binding(initialContent: any[]) {
  const model = createEditorField();
  const target = port();
  const editor = await openEditorBinding(await model.bind(), target, initialContent);
  return { model, target, editor };
}

function textStart(editor: any) {
  let start = -1;
  editor.prosemirrorState.doc.descendants((node: any, position: number) => {
    if (node.isText && start < 0) start = position;
  });
  if (start < 0) throw new Error("Missing text node");
  return start;
}

test("one-character edits emit one operation across document sizes", () => {
  for (const count of [100, 1000]) {
    const initial = Array.from({ length: count }, (_, index) => ({
      id: `p-${index}`,
      type: "paragraph" as const,
      props: {},
      content: [{ type: "text" as const, text: "seed", styles: {} }],
      children: [],
    }));
    const editor = BlockNoteEditor.create({ initialContent: initial });
    const transaction = editor.prosemirrorState.tr.insertText("!", textStart(editor));
    const [before, after] = editorTransactionBlocks(transaction);
    const state = {
      tree: { key: "tree", bytes: new ArrayBuffer(1) },
      blocks: new Map(
        initial.map((block) => [
          block.id,
          {
            id: { key: `${block.id}-node`, bytes: new ArrayBuffer(1) },
            positionId: { key: `${block.id}-position`, bytes: new ArrayBuffer(1) },
            map: { key: `${block.id}-map`, bytes: new ArrayBuffer(1) },
            parent: null,
            props: [],
            type: block.type,
          },
        ]),
      ),
      texts: new Map([
        [
          initial[0].id,
          {
            ref: { key: "p-0-text", bytes: new ArrayBuffer(1) },
            scalars: Array.from(initial[0].content[0].text, (_, scalarOffset) => ({
              operationId: { key: "p-0-write", bytes: new ArrayBuffer(1) },
              scalarOffset,
            })),
          },
        ],
      ]),
      tables: new Map(),
    } as any;
    const operations: any[] = [];
    const group = {
      text: {
        insert: (args: any) => {
          operations.push(args);
          return { id: { key: "inserted", bytes: new ArrayBuffer(1) } };
        },
        retract: (args: any) => operations.push(args),
        mark: {
          assign: (args: any) => operations.push(args),
          retract: (args: any) => operations.push(args),
        },
      },
    } as any;
    expect(before.size).toBe(count);
    expect(after.size).toBe(count);
    expect(editorTransactionTextTargets(state, before, after)).toEqual(["p-0"]);
    authorEditorTransaction(group, state, transaction, before, after);
    expect(operations).toHaveLength(1);
    expect(operations[0].target).toEqual(state.texts.get("p-0").ref);
  }
});

test("text edits preserve start, middle, and end semantics with unchanged and changed marks", async () => {
  const cases = [
    {
      name: "inserts at the start without changing marks",
      edit: (editor: any, start: number) => editor.prosemirrorState.tr.insertText("S", start),
      expected: [{ type: "text", text: "Sabcd", styles: {} }],
    },
    {
      name: "inserts in the middle while changing a retained mark",
      edit: (editor: any, start: number) =>
        editor.prosemirrorState.tr
          .insertText("M", start + 2)
          .addMark(start + 1, start + 2, editor.pmSchema.marks.bold.create()),
      expected: [
        { type: "text", text: "a", styles: {} },
        { type: "text", text: "b", styles: { bold: true } },
        { type: "text", text: "Mcd", styles: {} },
      ],
    },
    {
      name: "inserts at the end without changing marks",
      edit: (editor: any, start: number) => editor.prosemirrorState.tr.insertText("E", start + 4),
      expected: [{ type: "text", text: "abcdE", styles: {} }],
    },
    {
      name: "deletes at the start while changing a retained mark",
      edit: (editor: any, start: number) =>
        editor.prosemirrorState.tr
          .delete(start, start + 1)
          .addMark(start, start + 1, editor.pmSchema.marks.bold.create()),
      expected: [
        { type: "text", text: "b", styles: { bold: true } },
        { type: "text", text: "cd", styles: {} },
      ],
    },
    {
      name: "deletes in the middle without changing marks",
      edit: (editor: any, start: number) => editor.prosemirrorState.tr.delete(start + 1, start + 2),
      expected: [{ type: "text", text: "acd", styles: {} }],
    },
    {
      name: "deletes at the end while changing a retained mark",
      edit: (editor: any, start: number) =>
        editor.prosemirrorState.tr
          .delete(start + 3, start + 4)
          .addMark(start + 2, start + 3, editor.pmSchema.marks.bold.create()),
      expected: [
        { type: "text", text: "ab", styles: {} },
        { type: "text", text: "c", styles: { bold: true } },
      ],
    },
  ];
  for (const { name, edit, expected } of cases) {
    const { model, target, editor } = await binding([
      {
        id: "p",
        type: "paragraph",
        props: {},
        content: [{ type: "text", text: "abcd", styles: {} }],
        children: [],
      },
    ]);
    await editor.apply(edit(target.editor(), textStart(target.editor())));
    await editor.flush();
    expect((await readEditor(await model.bind())).document[0]!.content, name).toEqual(expected);
    await editor.close();
  }
});

test("retained mark reconciliation does not require scalar index lookup", async () => {
  const text = "x".repeat(32);
  const { model, target, editor } = await binding([
    {
      id: "p",
      type: "paragraph",
      props: {},
      content: [{ type: "text", text, styles: {} }],
      children: [],
    },
  ]);
  const snapshot = await readEditor(await model.bind());
  const current = snapshot.state.texts.get("p")!;
  const guardedScalars = [...current.scalars];
  Object.defineProperty(guardedScalars, "indexOf", {
    value: () => {
      throw new Error("retained scalar lookup is quadratic");
    },
  });
  const state = {
    ...snapshot.state,
    texts: new Map(snapshot.state.texts).set("p", {
      ...current,
      scalars: guardedScalars,
    }),
  };
  const transaction = target
    .editor()
    .prosemirrorState.tr.insertText("!", textStart(target.editor()) + text.length / 2);
  const [before, after] = editorTransactionBlocks(transaction);
  await (
    await model.bind()
  ).author((group: any) => {
    authorEditorTransaction(group, state, transaction, before, after);
    return null;
  });
  await editor.flush();
  expect((await readEditor(await model.bind())).document[0]!.content).toEqual([
    {
      type: "text",
      text: `${text.slice(0, text.length / 2)}!${text.slice(text.length / 2)}`,
      styles: {},
    },
  ]);
  await editor.close();
});

test("Unicode insertion, deletion, and mark changes roundtrip through one planned transaction each", async () => {
  const { model, target, editor } = await binding([
    {
      id: "p",
      type: "paragraph",
      props: {},
      content: [{ type: "text", text: "A🧪B", styles: {} }],
      children: [],
    },
  ]);
  let transaction = target
    .editor()
    .prosemirrorState.tr.addMark(2, 3, target.editor().pmSchema.marks.bold.create());
  await editor.apply(transaction);
  transaction = target
    .editor()
    .prosemirrorState.tr.removeMark(2, 3, target.editor().pmSchema.marks.bold);
  await editor.apply(transaction);
  transaction = target.editor().prosemirrorState.tr.insertText("é", 4);
  await editor.apply(transaction);
  transaction = target.editor().prosemirrorState.tr.delete(4, 5);
  await editor.apply(transaction);
  await editor.flush();
  const snapshot = await readEditor(await model.bind());
  expect(snapshot.document[0]!.content).toEqual([{ type: "text", text: "A🧪B", styles: {} }]);
  await editor.close();
});

test("block insertion, movement, and retraction lower real transactions to tree commands", async () => {
  const { model, target, editor } = await binding([
    {
      id: "a",
      type: "paragraph",
      props: {},
      content: [{ type: "text", text: "A", styles: {} }],
      children: [],
    },
    {
      id: "b",
      type: "paragraph",
      props: {},
      content: [{ type: "text", text: "B", styles: {} }],
      children: [],
    },
  ]);
  model.logs.length = 0;
  const schema = target.editor().pmSchema;
  const inserted = schema.nodes.blockContainer.create(
    { id: "c" },
    schema.nodes.paragraph.create(null, schema.text("C")),
  );
  await editor.apply(target.editor().prosemirrorState.tr.insert(1, inserted));
  await editor.flush();
  const group = target.editor().prosemirrorState.doc.firstChild!;
  const first = group.firstChild!;
  const move = target.editor().prosemirrorState.tr.delete(1, 1 + first.nodeSize);
  move.insert(1 + move.doc.firstChild!.content.size, first);
  await editor.apply(move);
  await editor.flush();
  const current = target.editor().prosemirrorState.doc.firstChild!.firstChild!;
  await editor.apply(target.editor().prosemirrorState.tr.delete(1, 1 + current.nodeSize));
  await editor.flush();
  expect(target.editor().document.map((block: any) => block.id)).toEqual(["b", "c"]);
  expect(model.logs.some(({ method }) => method === "tree.insert")).toBe(true);
  expect(model.logs.some(({ method }) => method === "tree.move")).toBe(true);
  expect(model.logs.some(({ method }) => method === "tree.retract")).toBe(true);
  await editor.close();
});

test("dependent block moves anchor to the placement created by the earlier move", async () => {
  const { model, target, editor } = await binding([
    {
      id: "a",
      type: "paragraph",
      props: {},
      content: [{ type: "text", text: "A", styles: {} }],
      children: [],
    },
    {
      id: "b",
      type: "paragraph",
      props: {},
      content: [{ type: "text", text: "B", styles: {} }],
      children: [],
    },
    {
      id: "c",
      type: "paragraph",
      props: {},
      content: [{ type: "text", text: "C", styles: {} }],
      children: [],
    },
  ]);
  const original = target.editor().prosemirrorState.doc;
  const group = original.firstChild!;
  const blocks: any[] = [];
  group.content.forEach((block: any) => blocks.push(block));
  const reordered = group.type.create(group.attrs, [blocks[1]!, blocks[2]!, blocks[0]!]);
  const transaction = target.editor().prosemirrorState.tr.replaceWith(0, group.nodeSize, reordered);
  model.logs.length = 0;
  await editor.apply(transaction);
  await editor.flush();
  const snapshot = await readEditor(await model.bind());
  expect(snapshot.document.map((block) => block.id)).toEqual(["b", "c", "a"]);
  expect(model.logs.filter(({ method }) => method === "tree.move")).toHaveLength(2);
  await editor.close();
});

test("table row and cell changes rematerialize through the planned table tree", async () => {
  const { model, target, editor } = await binding([
    {
      id: "table",
      type: "table",
      props: {},
      content: {
        type: "tableContent",
        columnWidths: [undefined],
        rows: [{ cells: [[{ type: "text", text: "one", styles: {} }]] }],
      },
      children: [],
    },
  ]);
  const before = await readEditor(await model.bind());
  const firstRow = before.state.tables.get("table")!.rows[0]!;
  const firstCell = firstRow.cells[0]!;
  const schema = target.editor().pmSchema;
  const cell = schema.nodes.tableCell.create(
    null,
    schema.nodes.paragraph.create(null, schema.text("two")),
  );
  const row = schema.nodes.tableRow.create(null, cell);
  model.logs.length = 0;
  const current = table(target.editor());
  await editor.apply(
    target.editor().prosemirrorState.tr.insert(current.position + current.node.nodeSize - 1, row),
  );
  await editor.flush();
  const snapshot = await readEditor(await model.bind());
  const content = snapshot.document[0]!.content as any;
  expect(content.rows).toHaveLength(2);
  expect(JSON.stringify(content)).toContain("two");
  expect(model.logs.some(({ method }) => method === "tree.insert")).toBe(true);
  const retained = snapshot.state.tables.get("table")!.rows[0]!;
  expect(retained.id.key).toBe(firstRow.id.key);
  expect(retained.cells[0]!.id.key).toBe(firstCell.id.key);
  await editor.close();
  const reopened = await openEditorBinding(await model.bind(), port(), []);
  const reread = await readEditor(await model.bind());
  expect(JSON.stringify(reread.document[0]!.content)).toContain("two");
  await reopened.close();
});

test("existing table cell text and marks keep the retained row and cell", async () => {
  const { model, target, editor } = await binding([
    {
      id: "table",
      type: "table",
      props: {},
      content: {
        type: "tableContent",
        columnWidths: [undefined],
        rows: [{ cells: [[{ type: "text", text: "one", styles: {} }]] }],
      },
      children: [],
    },
  ]);
  const before = await readEditor(await model.bind());
  const row = before.state.tables.get("table")!.rows[0]!;
  const cell = row.cells[0]!;
  let textPosition = -1;
  let cellPosition = -1;
  target.editor().prosemirrorState.doc.descendants((node: any, position: number) => {
    if (node.isText && node.text === "one") textPosition = position;
    if (node.type.name === "tableCell") cellPosition = position;
  });
  let transaction = target.editor().prosemirrorState.tr.insertText("!", textPosition + 1);
  transaction = transaction.addMark(
    textPosition,
    textPosition + 1,
    target.editor().pmSchema.marks.bold.create(),
  );
  const cellNode = target.editor().prosemirrorState.doc.nodeAt(cellPosition)!;
  transaction = transaction.setNodeMarkup(cellPosition, undefined, {
    ...cellNode.attrs,
    backgroundColor: "red",
  });
  await editor.apply(transaction);
  await editor.flush();
  const snapshot = await readEditor(await model.bind());
  const content = snapshot.document[0]!.content as any;
  expect(content.rows[0]!.cells[0]).toEqual({
    type: "tableCell",
    props: {
      backgroundColor: "red",
    },
    content: [
      { type: "text", text: "o", styles: { bold: true } },
      { type: "text", text: "!ne", styles: {} },
    ],
  });
  const retained = snapshot.state.tables.get("table")!.rows[0]!;
  expect(retained.id.key).toBe(row.id.key);
  expect(retained.cells[0]!.id.key).toBe(cell.id.key);
  await editor.close();
});

test("mixed table reorder and edit rejects before publishing", async () => {
  const { model, target, editor } = await binding([
    {
      id: "table",
      type: "table",
      props: {},
      content: {
        type: "tableContent",
        columnWidths: [undefined],
        rows: [
          { cells: [[{ type: "text", text: "A", styles: {} }]] },
          { cells: [[{ type: "text", text: "B", styles: {} }]] },
        ],
      },
      children: [],
    },
  ]);
  const current = table(target.editor());
  const rows: any[] = [];
  current.node.forEach((row: any) => rows.push(row));
  const changed = rows[0]!.type.create(
    rows[0]!.attrs,
    rows[0]!.content.firstChild!.type.create(
      rows[0]!.content.firstChild!.attrs,
      rows[0]!.content.firstChild!.content.firstChild!.type.create(
        rows[0]!.content.firstChild!.content.firstChild!.attrs,
        target.editor().pmSchema.nodes.paragraph.create(null, target.editor().pmSchema.text("A!")),
      ),
    ),
  );
  const publications = model.publications();
  await expect(editor.apply(replaceTable(target.editor(), [rows[1]!, changed]))).rejects.toThrow(
    "Ambiguous table row reorder",
  );
  expect(model.publications()).toBe(publications);
  expect(JSON.stringify((await readEditor(await model.bind())).document[0]!.content)).toContain(
    "A",
  );
  await editor.close();
});

test("middle table rows and cells retain causal identities through insertion and removal", async () => {
  const { model, target, editor } = await binding([
    {
      id: "table",
      type: "table",
      props: {},
      content: {
        type: "tableContent",
        columnWidths: [undefined, undefined, undefined],
        rows: [
          {
            cells: [
              [{ type: "text", text: "A", styles: {} }],
              [{ type: "text", text: "C", styles: {} }],
            ],
          },
          { cells: [[{ type: "text", text: "tail", styles: {} }]] },
        ],
      },
      children: [],
    },
  ]);
  const before = await readEditor(await model.bind());
  const tableState = before.state.tables.get("table")!;
  const firstRow = tableState.rows[0]!;
  const tailRow = tableState.rows[1]!;
  const firstCell = firstRow.cells[0]!;
  const lastCell = firstRow.cells[1]!;
  const schema = target.editor().pmSchema;
  const middleCell = schema.nodes.tableCell.create(
    null,
    schema.nodes.paragraph.create(null, schema.text("B")),
  );
  const middleRow = schema.nodes.tableRow.create(
    null,
    schema.nodes.tableCell.create(null, schema.nodes.paragraph.create(null, schema.text("middle"))),
  );
  const original = table(target.editor());
  const rows: any[] = [];
  original.node.forEach((row: any) => rows.push(row));
  await editor.apply(replaceTable(target.editor(), [rows[0]!, middleRow, rows[1]!]));
  await editor.flush();
  let snapshot = await readEditor(await model.bind());
  let content = snapshot.document[0]!.content as any;
  expect(content.rows.map((row: any) => JSON.stringify(row))).toEqual([
    expect.stringContaining("A"),
    expect.stringContaining("middle"),
    expect.stringContaining("tail"),
  ]);
  let retained = snapshot.state.tables.get("table")!;
  expect(retained.rows[0]!.id.key).toBe(firstRow.id.key);
  expect(retained.rows[2]!.id.key).toBe(tailRow.id.key);
  expect(retained.rows[0]!.cells[0]!.id.key).toBe(firstCell.id.key);
  const inserted = table(target.editor());
  const insertedRows: any[] = [];
  inserted.node.forEach((row: any) => insertedRows.push(row));
  const insertedCells: any[] = [];
  insertedRows[0]!.forEach((cell: any) => insertedCells.push(cell));
  const firstWithMiddleCell = insertedRows[0]!.type.create(insertedRows[0]!.attrs, [
    insertedCells[0]!,
    middleCell,
    insertedCells[1]!,
  ]);
  await editor.apply(
    replaceTable(target.editor(), [firstWithMiddleCell, insertedRows[1]!, insertedRows[2]!]),
  );
  await editor.flush();
  snapshot = await readEditor(await model.bind());
  retained = snapshot.state.tables.get("table")!;
  expect(retained.rows[0]!.cells[0]!.id.key).toBe(firstCell.id.key);
  expect(retained.rows[0]!.cells[2]!.id.key).toBe(lastCell.id.key);
  const withCell = table(target.editor());
  const withCellRows: any[] = [];
  withCell.node.forEach((row: any) => withCellRows.push(row));
  const withCellNodes: any[] = [];
  withCellRows[0]!.forEach((cell: any) => withCellNodes.push(cell));
  const firstWithoutMiddleCell = withCellRows[0]!.type.create(withCellRows[0]!.attrs, [
    withCellNodes[0]!,
    withCellNodes[2]!,
  ]);
  await editor.apply(
    replaceTable(target.editor(), [firstWithoutMiddleCell, withCellRows[1]!, withCellRows[2]!]),
  );
  await editor.flush();
  const withoutCell = table(target.editor());
  const withoutCellRows: any[] = [];
  withoutCell.node.forEach((row: any) => withoutCellRows.push(row));
  await editor.apply(replaceTable(target.editor(), [withoutCellRows[0]!, withoutCellRows[2]!]));
  await editor.flush();
  snapshot = await readEditor(await model.bind());
  content = snapshot.document[0]!.content as any;
  expect(JSON.stringify(content)).not.toContain("middle");
  expect(JSON.stringify(content)).not.toContain('"B"');
  retained = snapshot.state.tables.get("table")!;
  expect(retained.rows).toHaveLength(2);
  expect(retained.rows[0]!.id.key).toBe(firstRow.id.key);
  expect(retained.rows[1]!.id.key).toBe(tailRow.id.key);
  expect(retained.rows[0]!.cells[0]!.id.key).toBe(firstCell.id.key);
  expect(retained.rows[0]!.cells[1]!.id.key).toBe(lastCell.id.key);
  await editor.close();
});

test("table rows and cells move their retained causal identities across reopen", async () => {
  const { model, target, editor } = await binding([
    {
      id: "table",
      type: "table",
      props: {},
      content: {
        type: "tableContent",
        columnWidths: [undefined, undefined, undefined],
        rows: [
          {
            cells: [
              [{ type: "text", text: "A", styles: {} }],
              [{ type: "text", text: "B", styles: {} }],
              [{ type: "text", text: "C", styles: {} }],
            ],
          },
          { cells: [[{ type: "text", text: "tail", styles: {} }]] },
        ],
      },
      children: [],
    },
  ]);
  const before = await readEditor(await model.bind());
  const tableState = before.state.tables.get("table")!;
  const firstRow = tableState.rows[0]!;
  const tailRow = tableState.rows[1]!;
  const [firstCell, secondCell, thirdCell] = firstRow.cells;
  let current = table(target.editor());
  const rows: any[] = [];
  current.node.forEach((row: any) => rows.push(row));
  await editor.apply(replaceTable(target.editor(), [rows[1]!, rows[0]!]));
  await editor.flush();
  let snapshot = await readEditor(await model.bind());
  let retained = snapshot.state.tables.get("table")!;
  expect(retained.rows.map((row) => row.id.key)).toEqual([tailRow.id.key, firstRow.id.key]);
  current = table(target.editor());
  const reorderedRows: any[] = [];
  current.node.forEach((row: any) => reorderedRows.push(row));
  const cells: any[] = [];
  reorderedRows[1]!.forEach((cell: any) => cells.push(cell));
  const reorderedFirst = reorderedRows[1]!.type.create(reorderedRows[1]!.attrs, [
    cells[1]!,
    cells[2]!,
    cells[0]!,
  ]);
  model.logs.length = 0;
  await editor.apply(replaceTable(target.editor(), [reorderedRows[0]!, reorderedFirst]));
  await editor.flush();
  snapshot = await readEditor(await model.bind());
  retained = snapshot.state.tables.get("table")!;
  expect(retained.rows[1]!.cells.map((cell) => cell.id.key)).toEqual([
    secondCell!.id.key,
    thirdCell!.id.key,
    firstCell!.id.key,
  ]);
  expect(model.logs.filter(({ method }) => method === "tree.move")).toHaveLength(2);
  await editor.close();
  const reopened = await openEditorBinding(await model.bind(), port(), []);
  const reread = await readEditor(await model.bind());
  expect(JSON.stringify(reread.document[0]!.content)).toContain("tail");
  expect(JSON.stringify(reread.document[0]!.content)).toMatch(/B.*C.*A/);
  await reopened.close();
});

test("a change touching more blocks than one group carries is authored in document-ordered steps", () => {
  const entry = (index: number, parent: string | null = null, text = `t${index}`) => ({
    block: { id: `b${index}`, type: "paragraph", props: {}, content: text, children: [] },
    parent,
    index,
  });
  const first = entry(0);
  const before = new Map([["b0", first]]);
  const after = new Map<string, ReturnType<typeof entry>>(
    Array.from({ length: 40 }, (_, index) => [`b${index}`, index === 0 ? first : entry(index)]),
  );
  after.set("b40", entry(0, "b39"));
  after.set("b41", entry(1, "b39"));
  const steps = editorTransactionSteps(before as never, after as never, 16);
  expect(steps.map(([from, to]) => [from.size, to.size])).toEqual([
    [1, 17],
    [17, 33],
    [33, 42],
  ]);
  for (const [from, to] of steps) {
    for (const id of from.keys()) expect(to.has(id)).toBe(true);
    for (const [id, block] of to) {
      if (block.parent !== null) expect(to.has(block.parent)).toBe(true);
      expect(after.get(id)).toBe(block);
    }
  }
  expect(steps.at(-1)![1]).toBe(after);

  const small = editorTransactionSteps(
    before as never,
    new Map([["b0", entry(0, null, "x")]]) as never,
    16,
  );
  expect(small).toEqual([[before, new Map([["b0", entry(0, null, "x")]])]]);
});

test("a change whose blocks were only re-created authors nothing", () => {
  type Blocks = Parameters<typeof editorTransactionAuthors>[0];
  const entry = (index: number, text: string, parent: string | null = null) => ({
    block: {
      id: `b${index}`,
      type: "paragraph" as const,
      props: { backgroundColor: "default", textAlignment: "left" as const, textColor: "default" },
      content: [{ type: "text" as const, text, styles: {} }],
      children: [],
    },
    parent,
    index,
  });
  const blocks = (...entries: ReturnType<typeof entry>[]): Blocks =>
    new Map(entries.map((item) => [item.block.id, item]));
  const before = blocks(entry(0, "x"), entry(1, "y"));
  expect(editorTransactionAuthors(before, blocks(entry(0, "x"), entry(1, "y")))).toBe(false);
  expect(editorTransactionAuthors(before, blocks(entry(0, "x"), entry(1, "z")))).toBe(true);
  expect(
    editorTransactionAuthors(
      before,
      new Map([
        ["b1", entry(0, "y")],
        ["b0", entry(1, "x")],
      ]),
    ),
  ).toBe(true);
  expect(editorTransactionAuthors(before, blocks(entry(0, "x")))).toBe(true);
});
