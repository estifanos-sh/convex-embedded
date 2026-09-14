import { BlockNoteEditor } from "@blocknote/core";
import { expect, test } from "vitest";
import { createEditorField } from "./editor.fixture";
import { openEditorBinding, readEditor } from "./testkit/editor";
import { initializeEditor } from "../src/lib/editor";
import { nativeEditorDocument } from "../src/lib/editor-extension";
function port() {
  let editor: any;
  let mounted: any;
  let replacements = 0;
  return {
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

test("typed editor text survives close and reopening the same field", async () => {
  const model = createEditorField();
  const firstPort = port();
  const first = await openEditorBinding(model.bind(), firstPort, initial);
  expect(model.publications()).toBe(1);
  await first.apply(firstPort.editor().prosemirrorState.tr.insertText(" durable", 4));
  await first.flush();
  await first.close();
  const target = port();
  const reopened = await openEditorBinding(model.bind(), target, initial);
  expect(model.publications()).toBe(2);
  expect(target.editor().document[0].content[0].text).toBe("A durable🧪");
  await reopened.close();
});

test("reopens malformed causal state without rendering a block identity twice", async () => {
  const model = createEditorField();
  await model.bind().group.create((group) => {
    initializeEditor(group as never, [initial[0], initial[0]]);
    return null;
  });

  const target = port();
  const binding = await openEditorBinding(model.bind(), target, []);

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
  const first = await openEditorBinding(model.bind(), source, document);
  await first.flush();
  expect(model.logs.map(({ method }) => method)).toEqual(
    expect.arrayContaining(["tree.insert", "map.assign", "text.insert"]),
  );
  const publications = model.publications();
  await first.close();

  const target = port();
  const reopened = await openEditorBinding(model.bind(), target, []);
  expect(model.publications()).toBe(publications);
  expect(target.editor().document).toEqual(source.editor().document);
  await reopened.close();
});

test("local Unicode transactions publish once and remote refresh never authors", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(model.bind(), target, initial);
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

test("text marks are read with bounded concurrency instead of in a character waterfall", async () => {
  const model = createEditorField();
  const text = "x".repeat(32);
  const binding = await openEditorBinding(model.bind(), port(), [
    {
      ...initial[0],
      content: [{ type: "text", text, styles: {} }],
    },
  ]);

  expect(model.reads.filter((method) => method === "mark.list")).toHaveLength(text.length);
  expect(model.maxConcurrentMarkReads()).toBe(16);
  await binding.close();
});

test("a text edit refreshes only its causal text binding and keeps the mounted document", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(model.bind(), target, initial);
  const before = model.logs.length;
  const readsBefore = model.reads.length;
  const transaction = target.editor().prosemirrorState.tr.insertText("é", 4);
  target.commit(transaction.doc);
  const applying = binding.apply(transaction);
  await binding.flushCommits();
  await applying;
  await binding.flush();

  expect(model.logs.slice(before).map(({ method }) => method)).toEqual(["text.insert"]);
  expect(model.reads.slice(readsBefore)).toEqual(["container.get", "list"]);
  expect(target.replacements()).toBe(1);
  await binding.close();
});

test("an invalidation during the optimized text reread schedules a committed full refresh", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(model.bind(), target, initial);
  const transaction = target.editor().prosemirrorState.tr.insertText("é", 4);
  target.commit(transaction.doc);
  const readsBefore = model.reads.length;
  const deferred = model.deferNextTextList();

  const applying = binding.apply(transaction);
  const flushing = binding.flushCommits();
  await deferred.started;
  model.invalidate();
  deferred.release();
  await applying;
  await flushing;
  await binding.flush();

  const reads = model.reads.slice(readsBefore);
  expect(reads.slice(0, 2)).toEqual(["container.get", "list"]);
  expect(reads.filter((method) => method === "get")).toHaveLength(1);
  expect(reads.filter((method) => method === "mark.list")).toHaveLength(3);
  expect(target.current().textContent).toBe("Aé🧪");
  await binding.close();
});

test("committed remote invalidation rereads native state without writing it back", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(model.bind(), target, initial);
  const snapshot = await readEditor(model.field);
  const text = snapshot.state.texts.get("p")!;
  await model.bind().group.create((group: any) => {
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

test("a transaction callback failure restores committed content and reports the error", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(model.bind(), target, initial);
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

test("remote refresh waits for a local transaction burst and close drains it", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(model.bind(), target, initial);
  const first = target.editor().prosemirrorState.tr.insertText("1", 4);
  const second = target.editor().prosemirrorState.apply(first).tr.insertText("2", 5);
  const writes = [binding.apply(first)];
  model.invalidate();
  writes.push(binding.apply(second));
  await Promise.all(writes);
  const { flush } = binding;
  await flush();
  expect(target.editor().document[0].content[0].text).toBe("A12🧪");
  expect(model.publications()).toBe(2);
  const { close } = binding;
  const closing = close();
  expect(close()).toBe(closing);
  await closing;
  expect(binding.status().lifecycle).toBe("closed");
});

test("status-listener edits join the pending transaction burst", async () => {
  const model = createEditorField();
  const target = port();
  const binding = await openEditorBinding(model.bind(), target, initial);
  const editor = target.editor();
  const first = editor.prosemirrorState.tr.insertText("1", 4);
  const second = editor.prosemirrorState.apply(first).tr.insertText("2", 5);
  let submitted = false;
  let next: Promise<void> | undefined;
  binding.subscribe((status) => {
    if (!status.dirty || submitted) return;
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
