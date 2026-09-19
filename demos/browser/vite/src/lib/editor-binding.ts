import type { Block } from "@blocknote/core";
import type { Node } from "prosemirror-model";
import type { Transaction } from "prosemirror-state";
import {
  authorEditorTransaction,
  editorBlocksToDocument,
  editorTransactionBlocks,
  editorTransactionTextTargets,
  initializeEditor,
  readEditor,
  readEditorTexts,
  equalEditorStatus,
  refreshEditorTextBindings,
  type EditorField,
  type EditorState,
  type EditorStatus,
  type EditorTransaction,
  type Inline,
} from "./editor";

type TransactionBatch = {
  generation: number;
  promise: Promise<void>;
  reject(error: unknown): void;
  resolve(): void;
  transaction: EditorTransaction;
};

/**
 * How long a batch waits for the group ahead of it to settle before committing anyway.
 *
 * The deployment applies one replica's pushes in order, one at a time, so a group committed
 * while the previous one is still on the wire only queues behind it; every keystroke in a burst
 * would then wait for every push ahead of it. A batch instead joins the next group once the
 * field's pending push settles. The wait is bounded so a lane that cannot settle — offline, or a
 * slow round trip — still commits what was typed, at this rate.
 */
const DEFAULT_COMMIT_HOLD_MS = 250;

/** One binding decision, for a diagnostic listener; never on the document path. */
export type EditorBindingTrace =
  | { kind: "apply-rejected"; reason: string }
  | { kind: "replace"; blocks: number }
  | { kind: "refresh"; replaced: boolean; localWrites: number; blocks?: number }
  | { kind: "commit-failed"; message: string }
  | {
      kind: "commit";
      before: string[];
      after: string[];
      targets: { id: string; scalars: number; before: string; after: string }[] | null;
    }
  | { kind: "invalidated"; pendingWrites: number };

export type EditorBindingOptions = {
  commitHoldMs?: number;
  trace?: (event: EditorBindingTrace) => void;
};

export async function openEditorBinding(
  field: EditorField,
  port: {
    current?(): Node;
    /** Replace the inline content of the blocks named, by id; `null` when one is not a text block. */
    edit?(contents: ReadonlyMap<string, Inline>): Node | null;
    matches?(document: Block[]): boolean;
    replace(document: Block[]): Node;
  },
  initialDocument: Block[],
  options: EditorBindingOptions = {},
) {
  const commitHoldMs = options.commitHoldMs ?? DEFAULT_COMMIT_HOLD_MS;
  const trace = options.trace ?? (() => undefined);
  if (!Number.isFinite(commitHoldMs) || commitHoldMs < 0) {
    throw new Error("Editor commit hold must be a nonnegative finite number.");
  }
  let state: EditorState;
  let document: Node | undefined;
  let pending = Promise.resolve();
  let transactionBatch: TransactionBatch | undefined;
  let activeCommit = false;
  let commitTimer: ReturnType<typeof setTimeout> | undefined;
  let holdUntil = 0;
  let closed = false;
  let replacing = false;
  let revision = 0;
  let generation = 0;
  let commits = 0;
  let localWrites = 0;
  let localInvalidations = 0;
  let refreshRequested = false;
  let refreshQueued = false;
  let initialized = false;
  let error: Error | null = null;
  let closing: Promise<void> | undefined;
  let fieldStatus = field.status.get();
  let statusSnapshot: EditorStatus = { ...fieldStatus, queued: false };
  // The field's change journal, read from where the last read left off: which text containers
  // changed since, or that something structural did. A journal the field cannot serve — or one
  // that fell too far behind to resume — leaves every refresh a full read.
  let changeCursor: string | null = null;
  let changes = port.edit !== undefined;
  const dirtyTexts = new Set<string>();
  let structuralDirty = true;
  const listeners = new Set<(status: EditorStatus) => void>();
  const status = (): EditorStatus => statusSnapshot;
  const updateStatus = (): boolean => {
    const queued = localWrites > 0 || commits > 0;
    const next: EditorStatus = {
      ...fieldStatus,
      draft: queued || fieldStatus.draft,
      error: error ? { message: error.message } : fieldStatus.error,
      queued,
    };
    if (equalEditorStatus(statusSnapshot, next)) return false;
    statusSnapshot = next;
    return true;
  };
  const notify = () => {
    if (!updateStatus()) return;
    const next = statusSnapshot;
    const snapshot = Array.from(listeners);
    for (const listener of snapshot) {
      try {
        listener(next);
      } catch {}
    }
  };
  const replace = (blocks: Block[]) => {
    replacing = true;
    trace({ kind: "replace", blocks: blocks.length });
    try {
      document = port.replace(blocks);
    } finally {
      replacing = false;
    }
  };
  const enqueue = <T>(run: () => Promise<T>): Promise<T> => {
    commits++;
    const result = pending.then(run);
    pending = result
      .then(
        () => undefined,
        () => undefined,
      )
      .finally(() => {
        commits--;
        notify();
      });
    notify();
    return result;
  };
  const noteChanges = async () => {
    if (!changes) return;
    // Without a cursor the journal starts from its baseline, which the full read that follows
    // covers; the pages are read only for the cursor they end at.
    const baseline = changeCursor === null;
    try {
      let cursor = changeCursor;
      for (;;) {
        const page = await field.change.list({ paginationOpts: { numItems: 64, cursor } });
        if (!baseline) {
          for (const item of page.page) {
            if ((item.type === "text" || item.type === "textMark") && item.container.ref)
              dirtyTexts.add(item.container.ref.id.key);
            else structuralDirty = true;
          }
        }
        cursor = page.continueCursor;
        if (page.isDone) break;
      }
      changeCursor = cursor;
    } catch {
      if (baseline) changes = false;
      changeCursor = null;
      structuralDirty = true;
    }
    if (baseline) structuralDirty = true;
  };
  const refresh = async (forceReplace = false) => {
    const current = revision;
    await noteChanges();
    if (closed) return;
    if (!forceReplace && !structuralDirty && changes && port.edit) {
      if (dirtyTexts.size === 0) return;
      const dirty = new Set(dirtyTexts);
      dirtyTexts.clear();
      const texts = await readEditorTexts(field, state, dirty);
      if (closed) return;
      if (texts.structural) structuralDirty = true;
      else if (current !== revision || localWrites > 1 || transactionBatch !== undefined) {
        for (const container of dirty) dirtyTexts.add(container);
        refreshRequested = true;
        trace({ kind: "refresh", replaced: false, localWrites, blocks: texts.contents.size });
        return;
      } else {
        const edited = port.edit(texts.contents);
        if (edited !== null) {
          document = edited;
          trace({ kind: "refresh", replaced: true, localWrites, blocks: texts.contents.size });
          return;
        }
        structuralDirty = true;
      }
    }
    structuralDirty = false;
    dirtyTexts.clear();
    const snapshot = await readEditor(field);
    if (closed) return;
    state = snapshot.state;
    if (current !== revision) {
      refreshRequested = true;
      return;
    }
    if (!forceReplace && (localWrites > 1 || transactionBatch !== undefined)) {
      refreshRequested = true;
      trace({ kind: "refresh", replaced: false, localWrites });
      return;
    }
    if (port.matches?.(snapshot.document)) {
      const current = port.current?.();
      if (current) {
        document = current;
        trace({ kind: "refresh", replaced: false, localWrites });
        return;
      }
    }
    trace({ kind: "refresh", replaced: true, localWrites });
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
      trace({ kind: "invalidated", pendingWrites: localWrites });
      scheduleRefresh();
    },
  });
  const stopStatus = field.status.subscribe({
    listener: (next) => {
      fieldStatus = next;
      notify();
      if (!next.draft) submitTransactionBatch();
    },
  });
  try {
    if ((await field.root.get({ key: "blocks" })) === null) {
      try {
        await field.group.create((group) => {
          initializeEditor(group as never, initialDocument);
          return null;
        });
      } catch (cause) {
        if ((await field.root.get({ key: "blocks" })) === null) throw cause;
      }
    }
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
  const commit = async (transaction: EditorTransaction, acceptedGeneration: number) => {
    try {
      if (acceptedGeneration !== generation)
        throw new Error("Editor transaction was invalidated by a failed group");
      if (localInvalidations > 0) {
        refreshRequested = true;
        localInvalidations = 0;
      }
      const [before, after] = editorTransactionBlocks(transaction);
      const textTargets = editorTransactionTextTargets(state, before, after);
      trace({
        kind: "commit",
        before: [...before.keys()],
        after: [...after.keys()],
        targets:
          textTargets?.map((id) => ({
            id,
            scalars: state.texts.get(id)?.scalars.length ?? -1,
            before: JSON.stringify(before.get(id)?.block.content),
            after: JSON.stringify(after.get(id)?.block.content),
          })) ?? null,
      });
      await field.group.create((group) => {
        authorEditorTransaction(group as never, state, transaction, before, after);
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
        // Input typed after this transaction is still on its way: replacing the editor now would
        // take those keystrokes off the page until their own commit, and move the caret under a
        // writer who is still typing. The next batch's commit reconciles instead.
        if (
          !transactionBatch &&
          document?.eq(transaction.doc) &&
          (!current || !current.eq(transaction.doc))
        ) {
          replace(editorBlocksToDocument(after));
        }
      }
      error = null;
    } catch (cause) {
      generation++;
      revision++;
      trace({
        kind: "commit-failed",
        message: cause instanceof Error ? cause.message : String(cause),
      });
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
  };
  const clearCommitTimer = () => {
    if (commitTimer === undefined) return;
    clearTimeout(commitTimer);
    commitTimer = undefined;
  };
  const submitTransactionBatch = (force = false) => {
    const batch = transactionBatch;
    if (!batch || activeCommit) return;
    const wait = holdUntil - performance.now();
    if (!force && fieldStatus.draft && wait > 0) {
      commitTimer ??= setTimeout(() => {
        commitTimer = undefined;
        submitTransactionBatch();
      }, wait);
      return;
    }
    clearCommitTimer();
    transactionBatch = undefined;
    activeCommit = true;
    void enqueue(() => commit(batch.transaction, batch.generation))
      .then(
        () => batch.resolve(),
        (cause) => batch.reject(cause),
      )
      .finally(() => {
        activeCommit = false;
        submitTransactionBatch();
      });
  };
  const flushCommits = async () => {
    submitTransactionBatch(true);
    while (true) {
      const current = pending;
      await current;
      if (!transactionBatch && current === pending) return;
      submitTransactionBatch(true);
    }
  };
  return {
    apply(transaction: Transaction): Promise<void> {
      if (closed) return Promise.reject(new Error("Editor binding is closed"));
      if (replacing || !transaction.docChanged) return Promise.resolve();
      if (!document || !transaction.before.eq(document)) {
        trace({ kind: "apply-rejected", reason: "replaced document" });
        return Promise.reject(new Error("Editor transaction is based on a replaced document"));
      }
      document = transaction.doc;
      revision++;
      if (transactionBatch) {
        transactionBatch.transaction = {
          before: transactionBatch.transaction.before,
          doc: transaction.doc,
          docChanged: true,
        };
        return transactionBatch.promise;
      }
      let resolve!: () => void;
      let reject!: (error: unknown) => void;
      const promise = new Promise<void>((onResolve, onReject) => {
        resolve = onResolve;
        reject = onReject;
      });
      localWrites++;
      holdUntil = performance.now() + commitHoldMs;
      transactionBatch = {
        generation,
        promise,
        reject,
        resolve,
        transaction,
      };
      notify();
      submitTransactionBatch();
      return promise;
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
      closing = (async () => {
        try {
          await flushCommits();
          await field.close();
        } finally {
          stopStatus();
          notify();
          listeners.clear();
        }
      })();
      return closing;
    },
  };
}
