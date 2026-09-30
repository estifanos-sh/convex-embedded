import type { BlockNoteEditor } from "@blocknote/core";
import { useCallback, useEffect, useMemo, useState, useSyncExternalStore } from "react";

import type { Id } from "../../../../app/convex/_generated/dataModel";

import { Body } from "./body";
import { client } from "./client";

const noSubscription = () => () => {};

/** A document's body bound to `editor` while both are mounted. */
export function useBodyDocument(
  documentId: Id<"documents"> | null,
  editor: BlockNoteEditor,
  reopenNonce: number,
  reportError: (message: string) => void,
) {
  const [retryNonce, setRetryNonce] = useState(0);
  const body = useMemo(
    () => (documentId === null ? null : new Body(client, editor, documentId)),
    [documentId, editor, reopenNonce, retryNonce],
  );
  useEffect(() => {
    if (body === null) return;
    body.open();
    return () => {
      void body
        .close()
        .catch((error: unknown) =>
          reportError(error instanceof Error ? error.message : String(error)),
        );
    };
  }, [body, reportError]);
  useEffect(() => {
    if (body === null) return;
    const flush = () => void body.flush().catch(() => undefined);
    window.addEventListener("pagehide", flush);
    return () => window.removeEventListener("pagehide", flush);
  }, [body]);
  const status = useSyncExternalStore(
    body?.subscribe ?? noSubscription,
    () => body?.status ?? null,
    () => body?.status ?? null,
  );
  const flush = useCallback(async () => await body?.flush(), [body]);
  const close = useCallback(async () => await body?.close(), [body]);
  return {
    binding: body,
    close,
    error: status?.error?.message ?? null,
    flush,
    flushCommits: flush,
    pending: false,
    retry: () => setRetryNonce((current) => current + 1),
    status,
  };
}
