import { blockToNode, createExtension, type Block } from "@blocknote/core";
import { EditorState, Plugin, Selection, type Transaction } from "prosemirror-state";
import type { Node } from "prosemirror-model";

const remoteReplacement = "convexEmbedded.nativeEditorReplacement";
type Batch = readonly Transaction[];

export function nativeEditorOptions(options: {
  submit(transaction: Transaction): Promise<void>;
  onError(error: unknown): void;
  onView?(view: {
    state: EditorState;
    dispatch(transaction: Transaction): void;
  }): void | (() => void);
}) {
  const plugin = new Plugin<Batch>({
    state: {
      init: () => [],
      apply: (transaction, previous) =>
        transaction.getMeta("appendedTransaction") ? [...previous, transaction] : [transaction],
    },
    view: (view) => {
      let handled = plugin.getState(view.state);
      const release = options.onView?.(view);
      return {
        update(view) {
          const batch = plugin.getState(view.state);
          if (!batch || batch === handled) return;
          handled = batch;
          if (
            !batch.some((transaction) => transaction.docChanged) ||
            batch.some((transaction) => transaction.getMeta(remoteReplacement))
          )
            return;
          try {
            const combined = EditorState.create({
              schema: view.state.schema,
              doc: batch[0]!.before,
            }).tr;
            for (const transaction of batch)
              for (const step of transaction.steps) combined.step(step);
            if (!combined.doc.eq(view.state.doc))
              throw new Error("Editor transaction batch does not match committed view");
            void options.submit(combined).catch((error) => {
              try {
                options.onError(error);
              } catch {}
            });
          } catch (error) {
            try {
              options.onError(error);
            } catch {}
          }
        },
        destroy: () => release?.(),
      };
    },
  });
  return {
    disableExtensions: ["history", "trailingNode"],
    extensions: [createExtension({ key: "nativeTreeBinding", prosemirrorPlugins: [plugin] })],
  };
}

export function nativeEditorDocument(state: EditorState, document: Block[]) {
  return state.schema.nodes.blockGroup!.createChecked(
    null,
    document.map((block) => blockToNode(block, state.schema)),
  );
}

/**
 * Replace the editor's document with `document` and keep the caret where the writer left it.
 *
 * A whole-document replacement maps every selection inside it to its end, so a remote edit
 * landing mid-keystroke would send the next character to the bottom of the page. The caret is
 * kept by identity instead: the block it was in and its offset into that block, restored in the
 * new document when the block still exists.
 */
export function replaceNativeEditorDocument(
  view: { state: EditorState; dispatch(transaction: Transaction): void },
  document: Block[],
) {
  const caret = caretOf(view.state);
  const group = nativeEditorDocument(view.state, document);
  const transaction = view.state.tr
    .replaceWith(0, view.state.doc.content.size, group)
    .setMeta(remoteReplacement, true)
    .setMeta("addToHistory", false);
  const restored = caret === null ? null : caretIn(transaction.doc, caret);
  if (restored !== null)
    transaction.setSelection(Selection.near(transaction.doc.resolve(restored)));
  view.dispatch(transaction);
  return view.state.doc;
}

type Caret = { blockId: string; offset: number };

function caretOf(state: EditorState): Caret | null {
  const { $head } = state.selection;
  for (let depth = $head.depth; depth > 0; depth -= 1) {
    const node = $head.node(depth);
    if (node.type.name !== "blockContainer") continue;
    const id = node.attrs["id"];
    if (typeof id !== "string") return null;
    return { blockId: id, offset: $head.pos - $head.start(depth) };
  }
  return null;
}

function caretIn(doc: Node, caret: Caret): number | null {
  let found: number | null = null;
  doc.descendants((node, pos) => {
    if (found !== null) return false;
    if (node.type.name === "blockContainer" && node.attrs["id"] === caret.blockId) {
      found = pos + 1 + Math.min(caret.offset, node.content.size);
      return false;
    }
    return true;
  });
  return found;
}
