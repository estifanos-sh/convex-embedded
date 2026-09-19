import {
  blockToNode,
  createExtension,
  inlineContentToNodes,
  type Block,
  type BlockNoteEditor,
  type PartialInlineContent,
} from "@blocknote/core";
import { EditorState, Plugin, Selection, type Transaction } from "prosemirror-state";
import { Fragment, type Node } from "prosemirror-model";

const remoteReplacement = "convexEmbedded.nativeEditorReplacement";
type Batch = readonly Transaction[];

type EditorView = { state: EditorState; dispatch(transaction: Transaction): void };
export type NativeEditorView = EditorView & { editor: BlockNoteEditor<any, any, any> };

/** One change to the block structure, as a remote edit made it. */
export type NativeEditorStructure = {
  removed: string[];
  inserted: { block: Block; parent: string | null; before: string | null }[];
};

export function nativeEditorOptions(options: {
  submit(transaction: Transaction): Promise<void>;
  onError(error: unknown): void;
  onView?(view: EditorView, editor: BlockNoteEditor<any, any, any>): void | (() => void);
}) {
  let editor: BlockNoteEditor<any, any, any> | undefined;
  const plugin = new Plugin<Batch>({
    state: {
      init: () => [],
      apply: (transaction, previous) =>
        transaction.getMeta("appendedTransaction") ? [...previous, transaction] : [transaction],
    },
    view: (view) => {
      let handled = plugin.getState(view.state);
      if (!editor) throw new Error("Native editor extension has no editor");
      const release = options.onView?.(view, editor);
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
    extensions: [
      createExtension((context: { editor: BlockNoteEditor<any, any, any> }) => {
        editor = context.editor;
        return { key: "nativeTreeBinding", prosemirrorPlugins: [plugin] };
      })(),
    ],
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

/**
 * Replace the inline content of the blocks in `contents`, by block id, and keep the caret where
 * the writer left it. A remote edit to one paragraph touches that paragraph's node alone; the
 * rest of the document is not rebuilt, and the caret is restored the way a whole replacement
 * restores it — by block and offset — so a change in the writer's own block lands nearby.
 */
export function replaceNativeEditorBlockContents(
  view: { state: EditorState; dispatch(transaction: Transaction): void },
  contents: ReadonlyMap<string, PartialInlineContent<any, any>>,
): Node | null {
  const targets: { id: string; from: number; to: number; type: string }[] = [];
  view.state.doc.descendants((node, pos) => {
    if (node.type.name !== "blockContainer") return true;
    const id = node.attrs["id"];
    const content = node.firstChild;
    if (typeof id === "string" && contents.has(id) && content?.isTextblock)
      targets.push({
        id,
        from: pos + 2,
        to: pos + 1 + content.nodeSize - 1,
        type: content.type.name,
      });
    return true;
  });
  if (targets.length !== contents.size) return null;
  const caret = caretOf(view.state);
  const transaction = view.state.tr.setMeta(remoteReplacement, true).setMeta("addToHistory", false);
  for (const target of targets.sort((a, b) => b.from - a.from)) {
    const nodes = Fragment.from(
      inlineContentToNodes(contents.get(target.id)!, view.state.schema, target.type),
    );
    if (view.state.doc.slice(target.from, target.to).content.eq(nodes)) continue;
    transaction.replaceWith(target.from, target.to, nodes);
  }
  if (!transaction.docChanged) return view.state.doc;
  const restored = caret === null ? null : caretIn(transaction.doc, caret);
  if (restored !== null)
    transaction.setSelection(Selection.near(transaction.doc.resolve(restored)));
  view.dispatch(transaction);
  return view.state.doc;
}

/**
 * Remove and insert whole blocks where a remote edit removed and inserted them, and keep the
 * caret where the writer left it. An inserted block lands before the sibling named, or last
 * under its parent.
 */
export function restructureNativeEditor(
  view: NativeEditorView,
  structure: NativeEditorStructure,
): Node {
  const caret = caretOf(view.state);
  view.editor.transact((transaction) => {
    transaction.setMeta(remoteReplacement, true).setMeta("addToHistory", false);
    if (structure.removed.length > 0) {
      const present = structure.removed.filter((id) => view.editor.getBlock(id) !== undefined);
      if (present.length > 0) view.editor.removeBlocks(present);
    }
    for (const { block, parent, before } of structure.inserted) {
      if (view.editor.getBlock(block.id) !== undefined) view.editor.removeBlocks([block.id]);
      if (before !== null && view.editor.getBlock(before) !== undefined) {
        view.editor.insertBlocks([block], before, "before");
      } else if (parent !== null) {
        const parentBlock = view.editor.getBlock(parent);
        if (parentBlock === undefined) throw new Error("Inserted block has no parent on the page");
        view.editor.updateBlock(parent, { children: [...parentBlock.children, block] });
      } else {
        const last = view.editor.document.at(-1);
        if (last === undefined) throw new Error("Editor document has no block");
        view.editor.insertBlocks([block], last.id, "after");
      }
    }
    const restored = caret === null ? null : caretIn(transaction.doc, caret);
    if (restored !== null)
      transaction.setSelection(Selection.near(transaction.doc.resolve(restored)));
  });
  return view.state.doc;
}

/**
 * `fallbacks` lists the blocks before the caret's, nearest first: when the caret's block is gone
 * from the new document the caret lands at the end of the nearest of them that survived, instead
 * of at the end of the page.
 */
type Caret = { blockId: string; offset: number; fallbacks: string[] };

function caretOf(state: EditorState): Caret | null {
  const { $head } = state.selection;
  for (let depth = $head.depth; depth > 0; depth -= 1) {
    const node = $head.node(depth);
    if (node.type.name !== "blockContainer") continue;
    const id = node.attrs["id"];
    if (typeof id !== "string") return null;
    const fallbacks: string[] = [];
    state.doc.nodesBetween(0, $head.before(depth), (before) => {
      if (before.type.name === "blockContainer" && typeof before.attrs["id"] === "string")
        fallbacks.unshift(before.attrs["id"]);
      return true;
    });
    return { blockId: id, offset: $head.pos - $head.start(depth), fallbacks };
  }
  return null;
}

function caretIn(doc: Node, caret: Caret): number | null {
  const blocks = new Map<string, { pos: number; size: number; end: number }>();
  doc.descendants((node, pos) => {
    if (node.type.name === "blockContainer" && typeof node.attrs["id"] === "string")
      blocks.set(node.attrs["id"], {
        pos,
        size: node.content.size,
        end: pos + Math.max(node.firstChild?.nodeSize ?? 1, 1),
      });
    return true;
  });
  const own = blocks.get(caret.blockId);
  if (own) return own.pos + 1 + Math.min(caret.offset, own.size);
  for (const id of caret.fallbacks) {
    const block = blocks.get(id);
    if (block) return block.end;
  }
  return null;
}
