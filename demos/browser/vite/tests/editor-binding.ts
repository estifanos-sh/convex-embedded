import { BlockNoteEditor } from "@blocknote/core";
import { expect, test, vi } from "vitest";

const { docToBlocksCalls } = vi.hoisted(() => ({ docToBlocksCalls: vi.fn() }));
vi.mock("@blocknote/core", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@blocknote/core")>();
  return {
    ...actual,
    docToBlocks: (...args: Parameters<typeof actual.docToBlocks>) => {
      docToBlocksCalls();
      return actual.docToBlocks(...args);
    },
  };
});
import { createEditorField } from "./editor.fixture";
import { openEditorBinding, openEmptyEditorBinding, readEditor } from "./testkit/editor";
import { initializeEditor } from "../src/lib/editor";
import {
  nativeEditorDocument,
  replaceNativeEditorBlockContents,
  restructureNativeEditor,
} from "../src/lib/editor-extension";
function port() {
  let editor: any;
  let mounted: any;
  let replacements = 0;
  let edits = 0;
  const view = () => ({
    get state() {
      return editor.prosemirrorState;
    },
    dispatch: (transaction: any) =>
      editor.exec((_state: any, dispatch: any) => (dispatch(transaction), true)),
    editor,
  });
  return {
    edit(contents: any) {
      edits++;
      mounted = replaceNativeEditorBlockContents(view(), contents);
      return mounted;
    },
    restructure(structure: any) {
      edits++;
      mounted = restructureNativeEditor(view(), structure);
      return mounted;
    },
    edits: () => edits,
    current() {
      return mounted ?? editor.prosemirrorState.doc;
    },
    matches(document: any) {
      return (
        editor !== undefined &&
        (mounted ?? editor.prosemirrorState.doc).firstChild?.eq(
          nativeEditorDocument(editor.prosemirrorState, document),
        ) === true
      );
    },
    commit(document: any) {
      mounted = document;
    },
    replace(document: any) {
      editor = BlockNoteEditor.create({ initialContent: document });
      mounted = editor.prosemirrorState.doc;
      replacements++;
      return editor.prosemirrorState.doc;
    },
    editor: () => editor,
    replacements: () => replacements,
  };
}
const initial = [
  {
    id: "p",
    type: "paragraph",
    props: {},
    content: [{ type: "text", text: "A🧪", styles: {} }],
    children: [],
  },
] as any;

test("a commit parses each transaction document once and shares both maps", async () => {
  const model = createEditorField();
  const target = port();
  const editor = await openEditorBinding(await model.bind(), target, initial);
  docToBlocksCalls.mockClear();
  await editor.apply(target.editor().prosemirrorState.tr.insertText("!", 3));
  await editor.flush();
  expect(docToBlocksCalls).toHaveBeenCalledTimes(2);
  await editor.close();
});

test("opening a field with no blocks tree authors nothing; the first edit writes the tree", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEmptyEditorBinding(await model.bind(), target, initial);
  expect(model.publications()).toBe(0);
  expect(target.editor().document[0].content[0].text).toBe("A🧪");
  expect((await readEditor(model.field)).state.tree).toBeNull();

  await binding.apply(target.editor().prosemirrorState.tr.insertText(" first", 4));
  await binding.flush();
  expect(model.publications()).toBe(1);
  const snapshot = await readEditor(model.field);
  expect(snapshot.state.tree).not.toBeNull();
  expect(JSON.stringify(snapshot.document[0]?.content)).toContain("A first🧪");
  expect(target.editor().document[0].content[0].text).toBe("A first🧪");
  await binding.close();
});

test("a first edit that brings many blocks writes the tree-less document in bounded groups", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEmptyEditorBinding(await model.bind(), target, initial);
  const pasted = Array.from({ length: 40 }, (_, index) => ({
    id: `pasted-${index}`,
    type: "paragraph" as const,
    content: [{ type: "text" as const, text: `line ${index}`, styles: {} }],
  }));
  const editor = target.editor();
  const before = editor.prosemirrorState;
  editor.insertBlocks(pasted, editor.document[0].id, "after");
  const after = editor.prosemirrorState.doc;
  await binding.apply(before.tr.replaceWith(0, before.doc.content.size, after.content));
  await binding.flush();
  expect(model.publications()).toBe(3);
  const snapshot = await readEditor(model.field);
  expect(snapshot.document.map((block) => block.id)).toEqual([
    initial[0].id,
    ...pasted.map((block) => block.id),
  ]);
  await binding.close();
});

test("a burst typed into a tree-less document and closed at once is written whole", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEmptyEditorBinding(await model.bind(), target, initial);
  const first = target.editor().prosemirrorState.tr.insertText("1", 4);
  const second = target.editor().prosemirrorState.apply(first).tr.insertText("2", 5);
  const writes = [binding.apply(first), binding.apply(second)];
  const closing = binding.close();
  await Promise.all(writes);
  await closing;
  const snapshot = await readEditor(model.field);
  expect(snapshot.state.tree).not.toBeNull();
  expect(JSON.stringify(snapshot.document[0]?.content)).toContain("A12🧪");
});

test("an edit on a tree-less document another device started is rejected, not written over it", async () => {
  const model = createEditorField();
  const field = await model.bind();
  let started = false;
  const racing = {
    ...field,
    root: {
      ...field.root,
      get: async (args: { key: string }) => {
        if (!started || args.key !== "blocks") return field.root.get(args);
        started = false;
        return {
          key: "blocks",
          operationId: { key: "op_theirs", bytes: new ArrayBuffer(25) },
          value: { id: { key: "cc_theirs", bytes: new ArrayBuffer(25) }, kind: "tree" as const },
        };
      },
    },
  };
  const target = port();
  const binding = await openEmptyEditorBinding(racing, target, initial);
  started = true;
  const errors: string[] = [];
  await binding
    .apply(target.editor().prosemirrorState.tr.insertText(" mine", 4))
    .catch((error: Error) => errors.push(error.message));
  expect(errors).toEqual(["Editor transaction is based on a document another device started"]);
  expect(model.publications()).toBe(0);
  await binding.close();
});

test("typed editor text survives close and reopening the same field", async () => {
  const model = createEditorField();
  const firstPort = port();
  const first = await openEditorBinding(await model.bind(), firstPort, initial);
  expect(model.publications()).toBe(1);
  await first.apply(firstPort.editor().prosemirrorState.tr.insertText(" durable", 4));
  await first.flush();
  await first.close();
  const target = port();
  const reopened = await openEditorBinding(await model.bind(), target, initial);
  expect(model.publications()).toBe(2);
  expect(target.editor().document[0].content[0].text).toBe("A durable🧪");
  await reopened.close();
});

test("reopens malformed causal state without rendering a block identity twice", async () => {
  const model = createEditorField();
  await (
    await model.bind()
  ).author((group) => {
    initializeEditor(group as never, [initial[0], initial[0]]);
    return null;
  });

  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, []);

  expect(target.editor().document.map((block: { id: string }) => block.id)).toEqual(["p"]);
  await binding.close();
});

test("multiple BlockNote blocks reopen from causal state without the empty initializer", async () => {
  const model = createEditorField();
  const document = [
    {
      id: "heading",
      type: "heading",
      props: { level: 2 },
      content: [{ type: "text", text: "Persisted", styles: {} }],
      children: [],
    },
    {
      id: "paragraph",
      type: "paragraph",
      props: {},
      content: [{ type: "text", text: "one 🧪 two", styles: { bold: true } }],
      children: [],
    },
    {
      id: "quote",
      type: "quote",
      props: {},
      content: [{ type: "text", text: "third", styles: {} }],
      children: [],
    },
  ] as any;
  const source = port();
  const first = await openEditorBinding(await model.bind(), source, document);
  await first.flush();
  expect(model.logs.map(({ method }) => method)).toEqual(
    expect.arrayContaining(["tree.insert", "map.assign", "text.insert"]),
  );
  const publications = model.publications();
  await first.close();

  const target = port();
  const reopened = await openEditorBinding(await model.bind(), target, []);
  expect(model.publications()).toBe(publications);
  expect(target.editor().document).toEqual(source.editor().document);
  await reopened.close();
});

test("editor status emits one notification per successful transaction transition", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, initial);
  const statuses: ReturnType<typeof binding.status>[] = [];
  binding.subscribe((status) => statuses.push(status));

  await binding.apply(target.editor().prosemirrorState.tr.insertText("é", 4));
  await binding.flush();
  expect(
    statuses.map(({ lifecycle, draft, error, queued }) => ({ lifecycle, draft, error, queued })),
  ).toEqual([
    { lifecycle: "ready", draft: false, error: null, queued: false },
    { lifecycle: "ready", draft: true, error: null, queued: true },
    { lifecycle: "ready", draft: false, error: null, queued: false },
  ]);

  model.emitStatus({ lifecycle: "ready", draft: true, error: null });
  expect(binding.status()).toMatchObject({ draft: true, queued: false });
  await binding.close();
});

test("editor status reports failure and recovery transitions without duplicates", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, initial);
  const statuses: ReturnType<typeof binding.status>[] = [];
  binding.subscribe((status) => statuses.push(status));
  const invalid = target
    .editor()
    .prosemirrorState.tr.addMark(3, 4, target.editor().pmSchema.marks.link.create({ href: 123 }));

  await expect(binding.apply(invalid)).rejects.toThrow("mark value");
  const projections = statuses.map(({ lifecycle, draft, error }) => ({ lifecycle, draft, error }));
  expect(projections).toEqual([
    { lifecycle: "ready", draft: false, error: null },
    { lifecycle: "ready", draft: true, error: null },
    {
      lifecycle: "ready",
      draft: true,
      error: { message: "Invalid ProseMirror mark value" },
    },
    {
      lifecycle: "ready",
      draft: false,
      error: { message: "Invalid ProseMirror mark value" },
    },
  ]);
  await binding.close();
});

test("editor close emits one closed snapshot and retains its identity", async () => {
  const model = createEditorField();
  const binding = await openEditorBinding(await model.bind(), port(), initial);
  const statuses: ReturnType<typeof binding.status>[] = [];
  binding.subscribe((status) => statuses.push(status));

  const closing = binding.close();
  expect(binding.close()).toBe(closing);
  await closing;
  expect(statuses).toHaveLength(2);
  expect(statuses[1]!.lifecycle).toBe("closed");
  expect(binding.status()).toBe(statuses[1]);
});

test("editor status caches reads and retains identity for equivalent field emissions", async () => {
  const model = createEditorField();
  const binding = await openEditorBinding(await model.bind(), port(), initial);
  const statuses: ReturnType<typeof binding.status>[] = [];
  binding.subscribe((status) => statuses.push(status));
  const statusReads = model.statusReads();
  const ready = binding.status();
  expect(binding.status()).toBe(ready);
  expect(model.statusReads()).toBe(statusReads);

  model.emitStatus({ lifecycle: "ready", draft: false, error: null });
  model.emitStatus({ lifecycle: "ready", draft: false, error: null });
  expect(statuses).toHaveLength(1);
  expect(binding.status()).toBe(statuses[0]);
  expect(model.statusReads()).toBe(statusReads);

  model.emitStatus({
    lifecycle: "ready",
    draft: false,
    error: { code: "one", message: "field warning" },
  });
  expect(statuses).toHaveLength(2);
  expect(binding.status()).toBe(statuses[1]);
  model.emitStatus({
    lifecycle: "ready",
    draft: false,
    error: { code: "two", message: "field warning" },
  });
  expect(statuses).toHaveLength(3);
  expect(binding.status()).toBe(statuses[2]);
  await binding.close();
});

test("local Unicode transactions publish once and remote refresh never authors", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, initial);
  const editor = target.editor();
  await binding.apply(editor.prosemirrorState.tr.insertText("é", 4));
  expect(model.publications()).toBe(2);
  model.invalidate();
  await binding.flush();
  expect(target.editor().document[0].content[0].text).toBe("Aé🧪");
  expect(model.publications()).toBe(2);
  expect(binding.status().error).toBeNull();
  await binding.close();
});

test("styled text is read from its runs' marks without a read per character", async () => {
  const model = createEditorField();
  const text = "x".repeat(32);
  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, [
    {
      ...initial[0],
      content: [
        { type: "text", text, styles: {} },
        { type: "text", text: "bold", styles: { bold: true } },
      ],
    },
  ]);

  expect(model.reads.filter((method) => method === "mark.list")).toHaveLength(0);
  expect(target.editor().document[0]!.content).toEqual([
    { type: "text", text, styles: {} },
    { type: "text", text: "bold", styles: { bold: true } },
  ]);
  await binding.close();
});

test("a text edit binds the scalars its group wrote without reading the text back", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, initial);
  const before = model.logs.length;
  const readsBefore = model.reads.length;
  const transaction = target.editor().prosemirrorState.tr.insertText("é", 4);
  target.commit(transaction.doc);
  const applying = binding.apply(transaction);
  await binding.flushCommits();
  await applying;
  await binding.flush();

  expect(model.logs.slice(before).map(({ method }) => method)).toEqual(["text.insert"]);
  expect(model.reads.slice(readsBefore)).toEqual([]);
  expect(target.replacements()).toBe(1);

  // The next edit anchors on the scalar the first one wrote, which only the bound result names.
  const next = target.editor().prosemirrorState.apply(transaction).tr.insertText("!", 5);
  target.commit(next.doc);
  await binding.apply(next);
  await binding.flush();
  const snapshot = await readEditor(model.field);
  expect(JSON.stringify(snapshot.document[0]?.content)).toContain("Aé!🧪");
  await binding.close();
});

test("an invalidation while a group is being authored schedules a committed full refresh", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, initial);
  const transaction = target.editor().prosemirrorState.tr.insertText("é", 4);
  target.commit(transaction.doc);
  const readsBefore = model.reads.length;
  const deferred = model.deferNextExecute();

  const applying = binding.apply(transaction);
  const flushing = binding.flushCommits();
  await deferred.started;
  model.invalidate();
  deferred.release();
  await applying;
  await flushing;
  // The store announces the groups that landed a task later; that announcement is handed over
  // on the next scheduler turn.
  await new Promise((resolve) => setTimeout(resolve, 10));
  await binding.flush();

  // This field serves no journal, so each change is a full read of the document: one for the
  // invalidation, once the group is in, and one for the store's announcement of the groups.
  const reads = model.reads.slice(readsBefore);
  expect(reads.filter((method) => method === "get")).toHaveLength(2);
  expect(reads.filter((method) => method === "mark.list")).toHaveLength(0);
  expect(target.current().textContent).toBe("Aé🧪");
  await binding.close();
});

test("committed remote invalidation rereads native state without writing it back", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, initial);
  const snapshot = await readEditor(model.field);
  const text = snapshot.state.texts.get("p")!;
  await (
    await model.bind()
  ).author((group: any) => {
    group.text.insert({
      target: text.ref,
      at: { type: "after", anchor: text.scalars[0] },
      text: "remote",
    });
    return null;
  });
  model.invalidate();
  await binding.flush();
  expect(target.editor().document[0].content[0].text).toBe("Aremote🧪");
  expect(model.publications()).toBe(2);
  expect(target.replacements()).toBe(2);
  model.invalidate();
  model.invalidate();
  await binding.flush();
  expect(target.replacements()).toBe(2);
  await binding.close();
});

test("a remote text change read from the journal patches its block alone", async () => {
  const model = createEditorField();
  const field = await model.bind();
  let journal: any[] = [];
  const lists: (string | null)[] = [];
  const journaled = {
    ...field,
    change: {
      ...field.change,
      capture: async () => "steady",
      list: async ({ paginationOpts }: any) => {
        lists.push(paginationOpts.cursor);
        const page = journal;
        journal = [];
        return { page, isDone: true, continueCursor: "steady" };
      },
    },
  } as typeof field;
  const target = port();
  const binding = await openEditorBinding(journaled, target, initial);
  const snapshot = await readEditor(model.field);
  const text = snapshot.state.texts.get("p")!;
  await field.author((group: any) => {
    group.text.insert({
      target: text.ref,
      at: { type: "after", anchor: text.scalars[0] },
      text: "remote",
    });
    return null;
  });
  journal = [
    {
      type: "text",
      origin: { type: "import" },
      container: { kind: "text", ref: { id: text.ref, kind: "text" } },
    },
  ];
  const readsBefore = model.reads.length;
  model.invalidate();
  await binding.flush();

  expect(lists).toEqual(["steady"]);
  expect(target.editor().document[0].content[0].text).toBe("Aremote🧪");
  expect(target.replacements()).toBe(1);
  expect(target.edits()).toBe(1);
  expect(model.reads.slice(readsBefore)).toEqual(["container.get", "list"]);
  await binding.close();
});

test("a remote block read from the journal is inserted where the tree places it", async () => {
  const model = createEditorField();
  const field = await model.bind();
  let journal: any[] = [];
  const journaled = {
    ...field,
    change: {
      ...field.change,
      capture: async () => "steady",
      list: async () => {
        const page = journal;
        journal = [];
        return { page, isDone: true, continueCursor: "steady" };
      },
    },
  } as typeof field;
  const target = port();
  const binding = await openEditorBinding(journaled, target, initial);
  const snapshot = await readEditor(model.field);
  const treeRef = { id: snapshot.state.tree, kind: "tree" as const };
  await field.author((group: any) => {
    const map = group.map();
    group.tree.insert({ target: treeRef.id, parent: null, at: { type: "start" }, value: map });
    group.map.assign({ target: map, key: "id", value: "q" });
    group.map.assign({ target: map, key: "type", value: "paragraph" });
    const text = group.text();
    group.map.assign({ target: map, key: "content", value: text });
    group.text.insert({ target: text, at: { type: "end" }, text: "first" });
    return null;
  });
  const tree = (await field.container.get({ ref: treeRef as never })) as any;
  const nodes = (
    await tree.handle.list({ parentNodeId: null, paginationOpts: { numItems: 64, cursor: null } })
  ).page;
  expect(nodes).toHaveLength(2);
  const inserted = nodes[0];
  journal = [
    {
      type: "map",
      origin: { type: "import" },
      container: { kind: "map", ref: { id: inserted.value.id, kind: "map" } },
    },
    {
      type: "tree",
      origin: { type: "import" },
      container: { kind: "tree", ref: { id: snapshot.state.tree, kind: "tree" } },
      nodeId: inserted.id,
      previous: null,
      value: {
        id: inserted.id,
        parentNodeId: null,
        positionId: inserted.positionId,
        value: inserted.value,
      },
    },
  ];
  model.invalidate();
  await binding.flush();

  expect(target.editor().document.map((block: any) => block.id)).toEqual(["q", "p"]);
  expect(target.editor().document[0].content[0].text).toBe("first");
  expect(target.replacements()).toBe(1);
  expect(target.edits()).toBeGreaterThan(0);

  await field.author((group: any) => {
    group.tree.retract({ target: treeRef.id, node: inserted.id });
    return null;
  });
  journal = [
    {
      type: "tree",
      origin: { type: "import" },
      container: { kind: "tree", ref: { id: snapshot.state.tree, kind: "tree" } },
      nodeId: inserted.id,
      previous: {
        id: inserted.id,
        parentNodeId: null,
        positionId: inserted.positionId,
        value: inserted.value,
      },
      value: null,
    },
  ];
  model.invalidate();
  await binding.flush();
  expect(target.editor().document.map((block: any) => block.id)).toEqual(["p"]);
  expect(target.replacements()).toBe(1);
  await binding.close();
});

test("a transaction callback failure restores committed content and reports the error", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, initial);
  const editor = target.editor();
  const invalid = editor.prosemirrorState.tr
    .setNodeMarkup(2, editor.pmSchema.nodes.heading, { level: 2 })
    .addMark(3, 4, editor.pmSchema.marks.link.create({ href: 123 }));
  await expect(binding.apply(invalid)).rejects.toThrow("mark value");
  expect(model.publications()).toBe(1);
  expect(target.editor().document[0].type).toBe("paragraph");
  expect(target.editor().document[0].content[0].text).toBe("A🧪");
  expect(binding.status().error?.message).toContain("mark value");
  await binding.close();
});

test("starts authoring immediately and keeps one blocked successor while coalescing input", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, initial);
  const deferred = model.deferNextExecute();
  const editor = target.editor();
  const first = editor.prosemirrorState.tr.insertText("1", 4);
  const afterFirst = editor.prosemirrorState.apply(first);
  const second = afterFirst.tr.insertText("2", 5);
  const third = afterFirst.apply(second).tr.insertText("3", 6);

  const firstWrite = binding.apply(first);
  await deferred.started;
  expect(model.publications()).toBe(1);
  const secondWrite = binding.apply(second);
  const thirdWrite = binding.apply(third);
  expect(model.publications()).toBe(1);

  deferred.release();
  await Promise.all([firstWrite, secondWrite, thirdWrite]);
  await binding.flush();
  expect(model.publications()).toBe(3);
  expect(target.editor().document[0].content[0].text).toBe("A123🧪");
  await binding.close();
});

test("a zero hold preserves ordering without waiting for a timer", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, initial, { commitHoldMs: 0 });
  try {
    const first = target.editor().prosemirrorState.tr.insertText("1", 4);
    await binding.apply(first);
    const second = target.editor().prosemirrorState.tr.insertText("2", 5);
    await binding.apply(second);
    expect(model.publications()).toBe(3);
    expect(target.editor().document[0].content[0].text).toBe("A12🧪");
  } finally {
    await binding.close();
  }
});

test("continuous input authors immediately and coalesces successors behind a pending push", async () => {
  vi.useFakeTimers();
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, initial, {
    commitHoldMs: 250,
  });
  try {
    const editor = target.editor();
    const first = editor.prosemirrorState.tr.insertText("1", 4);
    await binding.apply(first);
    expect(model.publications()).toBe(2);
    model.emitStatus({ lifecycle: "ready", draft: true, error: null });
    const afterFirst = target.editor().prosemirrorState;
    const second = afterFirst.tr.insertText("2", 5);
    const third = afterFirst.apply(second).tr.insertText("3", 6);
    const secondWrite = binding.apply(second);
    await vi.advanceTimersByTimeAsync(20);
    expect(model.publications()).toBe(2);
    const thirdWrite = binding.apply(third);
    await vi.advanceTimersByTimeAsync(20);
    expect(model.publications()).toBe(2);
    model.emitStatus({ lifecycle: "ready", draft: false, error: null });
    await Promise.all([secondWrite, thirdWrite]);

    expect(model.publications()).toBe(3);
    expect(target.editor().document[0].content[0].text).toBe("A123🧪");
  } finally {
    await binding.close();
    vi.useRealTimers();
  }
});

test("a batch behind a push that never settles commits once the hold expires", async () => {
  vi.useFakeTimers();
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, initial, {
    commitHoldMs: 250,
  });
  try {
    const first = target.editor().prosemirrorState.tr.insertText("1", 4);
    await binding.apply(first);
    model.emitStatus({ lifecycle: "ready", draft: true, error: null });
    const secondWrite = binding.apply(target.editor().prosemirrorState.tr.insertText("2", 5));
    await vi.advanceTimersByTimeAsync(240);
    expect(model.publications()).toBe(2);
    await vi.advanceTimersByTimeAsync(20);
    await secondWrite;
    expect(model.publications()).toBe(3);
  } finally {
    await binding.close();
    vi.useRealTimers();
  }
});

test("a transaction during structural refresh updates the authored block instead of inserting it twice", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, initial);
  const schema = target.editor().pmSchema;
  const inserted = schema.nodes.blockContainer.create(
    { id: "c" },
    schema.nodes.paragraph.create(null, schema.text("C")),
  );
  const first = target.editor().prosemirrorState.tr.insert(1, inserted);
  const deferred = model.deferNextTextList();
  model.logs.length = 0;
  const firstWrite = binding.apply(first);
  await deferred.started;

  let textPosition = -1;
  first.doc.descendants((node: any, position: number) => {
    if (node.isText && node.text === "C") textPosition = position;
  });
  expect(textPosition).toBeGreaterThanOrEqual(0);
  const second = target
    .editor()
    .prosemirrorState.apply(first)
    .tr.insertText("!", textPosition + 1);
  const secondWrite = binding.apply(second);

  deferred.release();
  await Promise.all([firstWrite, secondWrite]);
  await binding.flush();
  expect(model.logs.filter(({ method }) => method === "tree.insert")).toHaveLength(1);
  expect(target.editor().document.map((block: { id: string }) => block.id)).toEqual(["c", "p"]);
  expect(target.editor().document[0].content[0].text).toBe("C!");
  await binding.close();
});

test("remote refresh waits for a local transaction burst and close drains it", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, initial);
  const first = target.editor().prosemirrorState.tr.insertText("1", 4);
  const second = target.editor().prosemirrorState.apply(first).tr.insertText("2", 5);
  const writes = [binding.apply(first)];
  model.invalidate();
  writes.push(binding.apply(second));
  await Promise.all(writes);
  const { flush } = binding;
  await flush();
  expect(target.editor().document[0].content[0].text).toBe("A12🧪");
  expect(model.publications()).toBe(3);
  const { close } = binding;
  const closing = close();
  expect(close()).toBe(closing);
  await closing;
  expect(binding.status().lifecycle).toBe("closed");
});

test("status-listener edits join the pending transaction burst", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(await model.bind(), target, initial);
  const editor = target.editor();
  const first = editor.prosemirrorState.tr.insertText("1", 4);
  const second = editor.prosemirrorState.apply(first).tr.insertText("2", 5);
  let submitted = false;
  let next: Promise<void> | undefined;
  binding.subscribe((status) => {
    if (!status.draft || submitted) return;
    submitted = true;
    next = binding.apply(second);
  });
  await binding.apply(first);
  await next;
  model.invalidate();
  await binding.flush();
  expect(target.editor().document[0].content[0].text).toBe("A12🧪");
  expect(model.publications()).toBe(2);
  await binding.close();
});

test("joining a block that a remote edit is landing in keeps the other blocks", async () => {
  const model = createEditorField();
  const field = await model.bind();
  let journal: any[] = [];
  const journaled = {
    ...field,
    change: {
      ...field.change,
      capture: async () => "steady",
      list: async () => {
        const page = journal;
        journal = [];
        return { page, isDone: true, continueCursor: "steady" };
      },
    },
  };
  const three = ["one", "two", "three"].map((text) => ({
    id: text,
    type: "paragraph",
    props: {},
    content: [{ type: "text", text, styles: {} }],
    children: [],
  })) as any;
  const target = port();
  const binding = await openEditorBinding(journaled, target, three);
  const two = (await readEditor(model.field)).state.texts.get("two");
  if (two === undefined) throw new Error("block two has no text");

  // A remote device appends to block two; its journal entry is read while local writes pend.
  const positions = () => {
    const found: Record<string, { start: number; end: number }> = {};
    target.editor().prosemirrorState.doc.descendants((node: any, pos: number) => {
      if (node.type.name === "blockContainer") {
        const content = node.firstChild;
        found[node.attrs.id] = { start: pos + 2, end: pos + 2 + content.content.size };
      }
      return true;
    });
    return found;
  };
  // The page applies its own transactions to the editor before handing them to the binding.
  const applyLocal = (transaction: any) => {
    target.editor().exec((_state: any, dispatch: any) => (dispatch(transaction), true));
    return binding.apply(transaction);
  };
  const first = target
    .editor()
    .prosemirrorState.tr.delete(positions().two.start, positions().two.start + 1);
  const pendingFirst = applyLocal(first);
  await (
    await model.bind()
  ).author((group: any) => {
    group.text.insert({ target: two.ref, at: { type: "end" }, text: " typed" });
    return null;
  });
  journal = [
    {
      type: "text",
      origin: { type: "import" },
      container: { kind: "text", ref: { id: two.ref, kind: "text" } },
    },
  ];
  model.invalidate();
  await pendingFirst;
  await binding.flush();
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(target.editor().document.map((block: any) => block.content?.[0]?.text)).toEqual([
    "one",
    "wo typed",
    "three",
  ]);
  // Then the local page joins block two into block one: delete across the block boundary.
  const after = positions();
  const join = target.editor().prosemirrorState.tr.delete(after.one.end, after.two.start);
  await applyLocal(join);
  await binding.flush();
  expect(target.editor().document.map((block: any) => block.content?.[0]?.text)).toEqual([
    "onewo typed",
    "three",
  ]);

  const snapshot = await readEditor(model.field);
  const blocks = new Map(
    snapshot.document.map((block: any) => [block.id as string, block.content?.[0]?.text ?? ""]),
  );
  expect([...blocks.keys()]).toContain("three");
  expect([...blocks.keys()]).not.toContain("two");
  expect(blocks.get("one")).toContain("one");
  await binding.close();
});
