import type { Block } from "@blocknote/core";
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";

import { api } from "../../../../app/convex/_generated/api";
import type { Id } from "../../../../app/convex/_generated/dataModel";

import { client } from "./client";
import { bodyOpenPhase, openBodyController, type BodyController } from "./body-controller";
import {
  nativeEditorDocument,
  nativeEditorOptions,
  replaceNativeEditorBlockContents,
  replaceNativeEditorDocument,
  restructureNativeEditor,
  type NativeEditorView,
} from "./editor-extension";

type EditorView = NativeEditorView;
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
  retryNonce: number,
  reportError: (message: string) => void,
  view: ViewPort,
  onOpened: (key: string) => void,
  onFailed: (key: string, message: string) => void,
): BodySession {
  const key = `${documentId}:${reopenNonce}:${retryNonce}`;
  const controller = openBodyController({
    initial: emptyBlocks,
    open: () =>
      client.doc({
        query: api.documents.body,
        args: { id: documentId },
      }),
    write: (edits) =>
      client.mutation(api.documents.editBody, { id: documentId, edits: [...edits] }),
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
    edit: (contents) => {
      const mounted = view.read();
      if (mounted === null) throw new Error("Body editor view is not mounted.");
      return replaceNativeEditorBlockContents(mounted, contents);
    },
    restructure: (structure) => {
      const mounted = view.read();
      if (mounted === null) throw new Error("Body editor view is not mounted.");
      return restructureNativeEditor(mounted, structure);
    },
    trace: (event) => {
      const sink = (globalThis as { __demoBodyTrace?: unknown[] }).__demoBodyTrace;
      if (Array.isArray(sink)) sink.push({ at: performance.now(), ...event });
      if (
        import.meta.env.DEV &&
        (event.kind === "commit-failed" || event.kind === "apply-rejected")
      )
        console.warn("editor", documentId, event);
    },
  });
  const extension = nativeEditorOptions({
    submit: (transaction) => controller.apply(transaction),
    onError: (cause) => {
      reportError(cause instanceof Error ? cause.message : String(cause));
    },
    onView: (pm, editor) => {
      let released = false;
      const mounted: EditorView = {
        get state() {
          return pm.state;
        },
        dispatch: (transaction) => pm.dispatch(transaction),
        editor,
      };
      view.set(mounted);
      void controller
        .open()
        .then(() => {
          if (!released) onOpened(key);
        })
        .catch((cause) => {
          if (released) return;
          const message = cause instanceof Error ? cause.message : String(cause);
          onFailed(key, message);
          reportError(message);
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
  const [failure, setFailure] = useState<{ key: string; message: string } | null>(null);
  const [retryNonce, setRetryNonce] = useState(0);
  const onOpened = useCallback((key: string) => {
    setOpenedKey(key);
    setFailure((current) => (current?.key === key ? null : current));
  }, []);
  const onFailed = useCallback((key: string, message: string) => {
    setFailure({ key, message });
  }, []);
  const session = useMemo<BodySession | null>(() => {
    if (documentId === null) return null;
    return createBodySession(
      documentId,
      reopenNonce,
      retryNonce,
      reportError,
      { clear: clearView, read: readView, set: setView },
      onOpened,
      onFailed,
    );
  }, [
    clearView,
    documentId,
    onFailed,
    onOpened,
    readView,
    reopenNonce,
    reportError,
    retryNonce,
    setView,
  ]);
  useEffect(
    () => () => {
      void session?.controller.close();
    },
    [session],
  );
  // A batch held for the push ahead of it is the only input the page has not committed; a page
  // on its way out commits it now rather than waiting for a settlement it will not see.
  useEffect(() => {
    if (session === null) return;
    const flush = () => void session.controller.flushCommits().catch(() => undefined);
    window.addEventListener("pagehide", flush);
    return () => window.removeEventListener("pagehide", flush);
  }, [session]);

  const subscribe = useCallback(
    (notify: () => void) => session?.controller.subscribe(notify) ?? noSubscription,
    [session],
  );
  const getStatus = useCallback(() => session?.controller.status() ?? null, [session]);
  const status = useSyncExternalStore(subscribe, getStatus, getStatus);
  const close = useCallback(async () => await session?.controller.close(), [session]);
  const flush = useCallback(async () => await session?.controller.flush(), [session]);
  const flushCommits = useCallback(async () => await session?.controller.flushCommits(), [session]);
  const retry = useCallback(() => setRetryNonce((current) => current + 1), []);
  const phase =
    session === null
      ? "ready"
      : bodyOpenPhase({
          failedKey: failure?.key ?? null,
          openedKey,
          sessionKey: session.key,
        });

  return {
    binding: session,
    close,
    error: phase === "failed" ? (failure?.message ?? "The document failed to open.") : null,
    flush,
    flushCommits,
    pending: phase === "pending",
    retry,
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
