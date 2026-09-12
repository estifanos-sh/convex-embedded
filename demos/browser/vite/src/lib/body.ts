import type { Block } from "@blocknote/core";
import type { EditorState, Transaction } from "prosemirror-state";
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";

import { api } from "../../../../../convex/_generated/api";
import type { Id } from "../../../../../convex/_generated/dataModel";

import { client } from "./client";
import { openBodyController, type BodyController } from "./body-controller";
import type { EditorField } from "./editor";
import {
  nativeEditorDocument,
  nativeEditorOptions,
  replaceNativeEditorDocument,
} from "./editor-extension";

type EditorView = { state: EditorState; dispatch(transaction: Transaction): void };
type ViewPort = {
  clear(mounted: EditorView): void;
  read(): EditorView | null;
  set(mounted: EditorView): void;
};
type BodySession = {
  controller: BodyController;
  documentId: Id<"documents">;
  extension: ReturnType<typeof nativeEditorOptions>;
  generation: number;
  key: string;
};

const noSubscription = () => {};

function createBodySession(
  documentId: Id<"documents">,
  reopenNonce: number,
  reportError: (message: string) => void,
  view: ViewPort,
  onOpened: (key: string) => void,
): BodySession {
  const key = `${documentId}:${reopenNonce}`;
  const controller = openBodyController({
    initial: emptyBlocks,
    open: async () =>
      (await client.doc({
        apply: api.documents.bodyApply,
        args: { id: documentId },
        capability: api.documents.body,
      })) as unknown as EditorField,
    current: () => {
      const mounted = view.read();
      if (mounted === null) throw new Error("Body editor view is not mounted.");
      return mounted.state.doc;
    },
    matches: (document) => {
      const mounted = view.read();
      return (
        mounted !== null &&
        mounted.state.doc.firstChild?.eq(nativeEditorDocument(mounted.state, document)) === true
      );
    },
    replace: (document) => {
      const mounted = view.read();
      if (mounted === null) throw new Error("Body editor view is not mounted.");
      return replaceNativeEditorDocument(mounted, document);
    },
  });
  const extension = nativeEditorOptions({
    submit: (transaction) => controller.apply(transaction),
    onError: (cause) => {
      reportError(cause instanceof Error ? cause.message : String(cause));
    },
    onView: (mounted) => {
      let released = false;
      view.set(mounted);
      void controller
        .open()
        .then(() => {
          if (!released) onOpened(key);
        })
        .catch((cause) => {
          if (!released) reportError(cause instanceof Error ? cause.message : String(cause));
        });
      return () => {
        released = true;
        view.clear(mounted);
        void controller.close();
      };
    },
  });
  return { controller, documentId, extension, generation: reopenNonce, key };
}

export function useBodyDocument(
  documentId: Id<"documents"> | null,
  reopenNonce: number,
  reportError: (message: string) => void,
) {
  const view = useRef<EditorView | null>(null);
  const readView = useCallback(() => view.current, []);
  const setView = useCallback((mounted: EditorView) => {
    view.current = mounted;
  }, []);
  const clearView = useCallback((mounted: EditorView) => {
    if (view.current === mounted) view.current = null;
  }, []);
  const [openedKey, setOpenedKey] = useState<string | null>(null);
  const session = useMemo<BodySession | null>(() => {
    if (documentId === null) return null;
    return createBodySession(
      documentId,
      reopenNonce,
      reportError,
      { clear: clearView, read: readView, set: setView },
      setOpenedKey,
    );
  }, [clearView, documentId, readView, reopenNonce, reportError, setView]);
  useEffect(
    () => () => {
      void session?.controller.close();
    },
    [session],
  );

  const subscribe = useCallback(
    (notify: () => void) => session?.controller.subscribe(notify) ?? noSubscription,
    [session],
  );
  const getStatus = useCallback(() => session?.controller.status() ?? null, [session]);
  const status = useSyncExternalStore(subscribe, getStatus, getStatus);
  const close = useCallback(async () => await session?.controller.close(), [session]);
  const flush = useCallback(async () => await session?.controller.flush(), [session]);
  const flushCommits = useCallback(async () => await session?.controller.flushCommits(), [session]);

  return {
    binding: session,
    close,
    flush,
    flushCommits,
    pending: session !== null && openedKey !== session.key,
    status,
  };
}

const emptyBlocks: Block[] = [
  {
    content: [],
    children: [],
    id: "body",
    props: { backgroundColor: "default", textAlignment: "left", textColor: "default" },
    type: "paragraph",
  },
];
