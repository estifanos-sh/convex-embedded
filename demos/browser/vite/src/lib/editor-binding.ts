import { docToBlocks, type Block } from "@blocknote/core";
import type { Node } from "prosemirror-model";
import type { Transaction } from "prosemirror-state";
import {
  authorEditorTransaction,
  editorTransactionTextTargets,
  initializeEditor,
  readEditor,
  refreshEditorTextBindings,
  type EditorField,
  type EditorState,
  type EditorStatus,
} from "./editor";

export async function openEditorBinding(
  field: EditorField,
  port: {
    current?(): Node;
    matches?(document: Block[]): boolean;
    replace(document: Block[]): Node;
  },
  initialDocument: Block[],
) {
  let state: EditorState;
  let document: Node | undefined;
  let pending = Promise.resolve();
  let closed = false;
  let replacing = false;
  let revision = 0;
  let generation = 0;
  let queued = 0;
  let localWrites = 0;
  let localInvalidations = 0;
  let refreshRequested = false;
  let refreshQueued = false;
  let initialized = false;
  let error: Error | null = null;
  let closing: Promise<void> | undefined;
  const listeners = new Set<(status: EditorStatus) => void>();
  const status = (): EditorStatus => ({
    ...field.status.get(),
    dirty: queued > 0 || field.status.get().dirty,
    error: error ? { message: error.message } : field.status.get().error,
  });
  const notify = () => {
    const snapshot = Array.from(listeners);
    for (const listener of snapshot) {
      try {
        listener(status());
      } catch {}
    }
  };
  const replace = (blocks: Block[]) => {
    replacing = true;
    try {
      document = port.replace(blocks);
    } finally {
      replacing = false;
    }
  };
  const enqueue = <T>(run: () => Promise<T>): Promise<T> => {
    queued++;
    const result = pending.then(run);
    pending = result
      .then(
        () => undefined,
        () => undefined,
      )
      .finally(() => {
        queued--;
        notify();
      });
    notify();
    return result;
  };
  const refresh = async (forceReplace = false) => {
    const current = revision;
    const snapshot = await readEditor(field);
    if (closed) return;
    if (current !== revision) {
      refreshRequested = true;
      return;
    }
    state = snapshot.state;
    if (!forceReplace && localWrites > 1) return;
    if (port.matches?.(snapshot.document)) {
      const current = port.current?.();
      if (current) {
        document = current;
        return;
      }
    }
    replace(snapshot.document);
  };
  const report = (cause: unknown) => {
    error = cause instanceof Error ? cause : new Error(String(cause));
    notify();
  };
  const scheduleRefresh = () => {
    if (closed || !initialized || !refreshRequested || refreshQueued || localWrites > 0) return;
    refreshQueued = true;
    void enqueue(async () => {
      try {
        if (localWrites === 0 && !closed) {
          refreshRequested = false;
          await refresh();
        }
      } finally {
        refreshQueued = false;
        scheduleRefresh();
      }
    }).catch(report);
  };
  const stopChanges = field.change.subscribe({
    listener: () => {
      if (localWrites > 0) localInvalidations++;
      else refreshRequested = true;
      scheduleRefresh();
    },
  });
  const stopStatus = field.status.subscribe({ listener: notify });
  try {
    if ((await field.root.get({ key: "blocks" })) === null)
      await field.group.create((group) => {
        initializeEditor(group as never, initialDocument);
        return null;
      });
    refreshRequested = false;
    await refresh();
    initialized = true;
    scheduleRefresh();
  } catch (cause) {
    stopChanges();
    stopStatus();
    await field.close();
    throw cause;
  }
  const flushCommits = async () => {
    while (true) {
      const current = pending;
      await current;
      if (current === pending) return;
    }
  };
  return {
    apply(transaction: Transaction): Promise<void> {
      if (closed) return Promise.reject(new Error("Editor binding is closed"));
      if (replacing || !transaction.docChanged) return Promise.resolve();
      if (!document || !transaction.before.eq(document))
        return Promise.reject(new Error("Editor transaction is based on a replaced document"));
      document = transaction.doc;
      revision++;
      localWrites++;
      const acceptedGeneration = generation;
      return enqueue(async () => {
        try {
          if (acceptedGeneration !== generation)
            throw new Error("Editor transaction was invalidated by a failed group");
          if (localInvalidations > 0) {
            refreshRequested = true;
            localInvalidations = 0;
          }
          const textTargets = editorTransactionTextTargets(state, transaction);
          await field.group.create((group) => {
            authorEditorTransaction(group as never, state, transaction);
            return null;
          });
          if (localInvalidations > 1) refreshRequested = true;
          localInvalidations = 0;
          if (textTargets === null || refreshRequested) {
            refreshRequested = false;
            await refresh();
          } else {
            await refreshEditorTextBindings(field, state, textTargets);
            const current = port.current?.();
            if (document?.eq(transaction.doc) && (!current || !current.eq(transaction.doc))) {
              replace(docToBlocks(transaction.doc) as Block[]);
            }
          }
          error = null;
        } catch (cause) {
          generation++;
          revision++;
          report(cause);
          await refresh(true);
          throw cause;
        } finally {
          if (localInvalidations > 0) {
            refreshRequested = true;
            localInvalidations = 0;
          }
          localWrites--;
          scheduleRefresh();
        }
      });
    },
    status,
    subscribe(listener: (status: EditorStatus) => void) {
      listeners.add(listener);
      try {
        listener(status());
      } catch {}
      return () => {
        listeners.delete(listener);
      };
    },
    flushCommits,
    flush: async () => {
      await flushCommits();
      await field.flush();
    },
    close: () => {
      if (closing) return closing;
      closed = true;
      stopChanges();
      stopStatus();
      closing = (async () => {
        await flushCommits();
        await field.close();
        notify();
        listeners.clear();
      })();
      return closing;
    },
  };
}
