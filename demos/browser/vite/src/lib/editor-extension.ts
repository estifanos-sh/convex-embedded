import { blockToNode, createExtension, type Block } from "@blocknote/core";
import { EditorState, Plugin, type Transaction } from "prosemirror-state";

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

export function replaceNativeEditorDocument(
  view: { state: EditorState; dispatch(transaction: Transaction): void },
  document: Block[],
) {
  const group = nativeEditorDocument(view.state, document);
  view.dispatch(
    view.state.tr
      .replaceWith(0, view.state.doc.content.size, group)
      .setMeta(remoteReplacement, true)
      .setMeta("addToHistory", false),
  );
  return view.state.doc;
}
