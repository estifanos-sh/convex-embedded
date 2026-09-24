import { BlockNoteEditor, type Block } from "@blocknote/core";
import { TextSelection } from "prosemirror-state";
import { expect, test, vi } from "vitest";
import { createEditorField } from "./editor.fixture";
import { openEditorBinding, readEditor } from "./testkit/editor";
import {
  nativeEditorDocument,
  nativeEditorOptions,
  replaceNativeEditorDocument,
} from "../src/lib/editor-extension";
function editorHarness(
  submit = vi.fn(async (_transaction: any): Promise<void> => undefined),
  onError = vi.fn(),
  onView?: (view: unknown) => void | (() => void),
) {
  const editor = BlockNoteEditor.create({
    initialContent: [{ id: "p", type: "paragraph", content: "A🧪" }],
    ...nativeEditorOptions({ submit, onError, onView }),
  });
  const extension = editor.getExtension("nativeTreeBinding");
  const plugin = extension?.prosemirrorPlugins?.[0];
  if (!plugin?.spec.view) throw new Error("Missing native tree binding view");
  let pluginView: any;
  const view: any = {
    state: editor.prosemirrorState.reconfigure({
      plugins: editor._tiptapEditor.extensionManager.plugins,
    }),
    dispatch(transaction: any) {
      const previous = view.state;
      const accepted = previous.applyTransaction(transaction);
      view.state = accepted.state;
      pluginView.update(view, previous);
      return accepted.transactions;
    },
  };
  pluginView = plugin.spec.view(view);
  return { editor, view, submit, onError, destroy: () => pluginView.destroy?.() };
}

test("native editor setup observes and releases its mounted ProseMirror view", () => {
  const release = vi.fn();
  const onView = vi.fn((_view: unknown) => release);
  const h = editorHarness(undefined, undefined, onView);

  expect(onView).toHaveBeenCalledOnce();
  expect(onView.mock.calls[0]![0]).toBe(h.view);
  expect(release).not.toHaveBeenCalled();

  h.destroy();
  expect(release).toHaveBeenCalledOnce();
});

test("accepted ProseMirror batches include appended IDs and submit only after view update", () => {
  const h = editorHarness();
  expect(h.editor.getExtension("history")).toBeUndefined();
  const before = h.view.state;
  const paragraph = before.schema.nodes.paragraph.create(null, before.schema.text("paste"));
  const block = before.schema.nodes.blockContainer.create(null, paragraph);
  const transactions = h.view.dispatch(before.tr.insert(1, block));
  expect(transactions.length).toBeGreaterThan(1);
  expect(h.submit).toHaveBeenCalledOnce();
  const combined = h.submit.mock.calls[0]![0];
  expect(combined.before.eq(before.doc)).toBe(true);
  expect(combined.doc.eq(h.view.state.doc)).toBe(true);
  const ids: string[] = [];
  combined.doc.descendants((node: any) => {
    if (node.type.name === "blockContainer") ids.push(node.attrs.id);
  });
  expect(ids.every((id) => typeof id === "string" && id.length > 0)).toBe(true);
  expect(new Set(ids).size).toBe(ids.length);
  h.destroy();
});

test("remote replacement and selection-only updates cannot author or enter history", () => {
  const h = editorHarness();
  let remote: any;
  const dispatch = h.view.dispatch;
  h.view.dispatch = (transaction: any) => {
    remote = transaction;
    return dispatch(transaction);
  };
  replaceNativeEditorDocument(h.view, [
    {
      id: "remote",
      type: "paragraph",
      props: { backgroundColor: "default", textColor: "default", textAlignment: "left" },
      content: [{ type: "text", text: "remote🧪", styles: {} }],
      children: [],
    },
  ]);
  expect(remote.getMeta("addToHistory")).toBe(false);
  expect(h.submit).not.toHaveBeenCalled();
  h.view.dispatch(h.view.state.tr.setMeta("selection-only", true));
  expect(h.submit).not.toHaveBeenCalled();
  h.destroy();
});

test("native submit failures are reported without dispatching compensating local writes", async () => {
  const fail = new Error("native refusal");
  const h = editorHarness(
    vi.fn(async () => {
      throw fail;
    }),
  );
  h.view.dispatch(h.view.state.tr.insertText("é", 4));
  await vi.waitFor(() => expect(h.onError).toHaveBeenCalledWith(fail));
  expect(h.submit).toHaveBeenCalledOnce();
  h.destroy();
});

test("a mounted local edit refreshes bindings without replacing the ProseMirror document", async () => {
  const model = createEditorField();
  let binding: Awaited<ReturnType<typeof openEditorBinding>>;
  const h = editorHarness(vi.fn(async (transaction) => binding.apply(transaction)));
  let replacements = 0;
  binding = await openEditorBinding(
    await model.bind(),
    {
      current: () => h.view.state.doc,
      matches: (document) =>
        h.view.state.doc.firstChild?.eq(nativeEditorDocument(h.view.state, document)) === true,
      replace: (document) => {
        replacements++;
        return replaceNativeEditorDocument(h.view, document);
      },
    },
    h.editor.document,
  );
  model.logs.length = 0;

  h.view.dispatch(h.view.state.tr.insertText("é", 4));
  await binding.flush();

  expect(model.logs.map(({ method }) => method)).toEqual(["text.insert"]);
  expect(replacements).toBe(0);
  expect(h.submit).toHaveBeenCalledOnce();
  await binding.close();
  h.destroy();
});

test("remote non-paragraph endings create no view-only block and subsequent insertion has native identity", async () => {
  const model = createEditorField();
  let binding: Awaited<ReturnType<typeof openEditorBinding>>;
  const h = editorHarness(vi.fn(async (transaction) => binding.apply(transaction)));
  expect(h.editor.getExtension("trailingNode")).toBeUndefined();
  const document = BlockNoteEditor.create({
    initialContent: [{ id: "heading", type: "heading", content: "remote" }],
  }).document;
  binding = await openEditorBinding(
    await model.bind(),
    { replace: (document) => replaceNativeEditorDocument(h.view, document) },
    document,
  );
  expect(h.view.state.doc.firstChild.childCount).toBe(1);
  expect(h.submit).not.toHaveBeenCalled();
  const paragraph = h.view.state.schema.nodes.paragraph.create(
    null,
    h.view.state.schema.text("new🧪"),
  );
  const block = h.view.state.schema.nodes.blockContainer.create(null, paragraph);
  h.view.dispatch(h.view.state.tr.insert(1 + h.view.state.doc.firstChild.content.size, block));
  await binding.flush();
  expect(h.onError).not.toHaveBeenCalled();
  expect(model.publications()).toBe(2);
  const snapshot = await readEditor(model.field);
  const id = h.view.state.doc.firstChild.lastChild.attrs.id;
  expect(snapshot.state.blocks.has(id)).toBe(true);
  expect(snapshot.document.at(-1)!.content).toEqual([{ type: "text", text: "new🧪", styles: {} }]);
  await binding.close();
  h.destroy();
});

test("filtered transactions never reach native authoring", () => {
  const h = editorHarness();
  const stop = h.editor.onBeforeChange(() => false);
  expect(h.view.dispatch(h.view.state.tr.insertText("filtered", 4))).toHaveLength(0);
  expect(h.submit).not.toHaveBeenCalled();
  stop();
  h.destroy();
});

const paragraph = (id: string, text: string): Block =>
  ({
    id,
    type: "paragraph",
    props: { backgroundColor: "default", textColor: "default", textAlignment: "left" },
    content: [{ type: "text", text, styles: {} }],
    children: [],
  }) as Block;

function caretText(view: any) {
  const { $head } = view.state.selection;
  return { text: $head.parent.textContent, offset: $head.parentOffset };
}

test("a remote replacement keeps the caret in its block at its offset", () => {
  const h = editorHarness();
  replaceNativeEditorDocument(h.view, [paragraph("p", "alpha"), paragraph("q", "beta")]);
  let qStart = -1;
  h.view.state.doc.descendants((node: any, pos: number) => {
    if (node.type.name === "blockContainer" && node.attrs.id === "q") qStart = pos + 2;
  });
  h.view.dispatch(h.view.state.tr.setSelection(TextSelection.create(h.view.state.doc, qStart + 2)));
  expect(caretText(h.view)).toEqual({ text: "beta", offset: 2 });

  replaceNativeEditorDocument(h.view, [
    paragraph("p", "alpha one"),
    paragraph("r", "remote"),
    paragraph("q", "beta"),
  ]);
  expect(caretText(h.view)).toEqual({ text: "beta", offset: 2 });
  h.destroy();
});

test("a remote replacement that drops the caret's block lands at the end of the block before it", () => {
  const h = editorHarness();
  replaceNativeEditorDocument(h.view, [
    paragraph("p", "alpha"),
    paragraph("q", "beta"),
    paragraph("s", "gamma"),
  ]);
  let qStart = -1;
  h.view.state.doc.descendants((node: any, pos: number) => {
    if (node.type.name === "blockContainer" && node.attrs.id === "q") qStart = pos + 2;
  });
  h.view.dispatch(h.view.state.tr.setSelection(TextSelection.create(h.view.state.doc, qStart + 2)));
  expect(caretText(h.view)).toEqual({ text: "beta", offset: 2 });

  replaceNativeEditorDocument(h.view, [paragraph("p", "alpha"), paragraph("s", "gamma")]);
  expect(caretText(h.view)).toEqual({ text: "alpha", offset: 5 });
  h.destroy();
});
