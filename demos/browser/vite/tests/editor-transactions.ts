import { BlockNoteEditor } from "@blocknote/core";
import { expect, test } from "vitest";
import { createEditorField } from "./editor.fixture";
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
  const editor = await openEditorBinding(model.bind(), target, initialContent);
  return { model, target, editor };
}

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
  const snapshot = await readEditor(model.bind());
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
  const document = target.editor().prosemirrorState.doc;
  const first = document.firstChild!;
  const move = target.editor().prosemirrorState.tr.delete(0, first.nodeSize);
  move.insert(move.doc.content.size, first);
  await editor.apply(move);
  const current = target.editor().prosemirrorState.doc.firstChild!;
  await editor.apply(target.editor().prosemirrorState.tr.delete(0, current.nodeSize));
  await editor.flush();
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
  const snapshot = await readEditor(model.bind());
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
  const before = await readEditor(model.bind());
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
  const snapshot = await readEditor(model.bind());
  const content = snapshot.document[0]!.content as any;
  expect(content.rows).toHaveLength(2);
  expect(JSON.stringify(content)).toContain("two");
  expect(model.logs.some(({ method }) => method === "tree.insert")).toBe(true);
  const retained = snapshot.state.tables.get("table")!.rows[0]!;
  expect(retained.id.key).toBe(firstRow.id.key);
  expect(retained.cells[0]!.id.key).toBe(firstCell.id.key);
  await editor.close();
  const reopened = await openEditorBinding(model.bind(), port(), []);
  const reread = await readEditor(model.bind());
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
  const before = await readEditor(model.bind());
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
  const snapshot = await readEditor(model.bind());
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
  expect(JSON.stringify((await readEditor(model.bind())).document[0]!.content)).toContain("A");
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
  const before = await readEditor(model.bind());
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
  let snapshot = await readEditor(model.bind());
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
  snapshot = await readEditor(model.bind());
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
  snapshot = await readEditor(model.bind());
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
  const before = await readEditor(model.bind());
  const tableState = before.state.tables.get("table")!;
  const firstRow = tableState.rows[0]!;
  const tailRow = tableState.rows[1]!;
  const [firstCell, secondCell, thirdCell] = firstRow.cells;
  let current = table(target.editor());
  const rows: any[] = [];
  current.node.forEach((row: any) => rows.push(row));
  await editor.apply(replaceTable(target.editor(), [rows[1]!, rows[0]!]));
  await editor.flush();
  let snapshot = await readEditor(model.bind());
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
  snapshot = await readEditor(model.bind());
  retained = snapshot.state.tables.get("table")!;
  expect(retained.rows[1]!.cells.map((cell) => cell.id.key)).toEqual([
    secondCell!.id.key,
    thirdCell!.id.key,
    firstCell!.id.key,
  ]);
  expect(model.logs.filter(({ method }) => method === "tree.move")).toHaveLength(2);
  await editor.close();
  const reopened = await openEditorBinding(model.bind(), port(), []);
  const reread = await readEditor(model.bind());
  expect(JSON.stringify(reread.document[0]!.content)).toContain("tail");
  expect(JSON.stringify(reread.document[0]!.content)).toMatch(/B.*C.*A/);
  await reopened.close();
});
