import type { Block } from "@blocknote/core";
import type { Node } from "prosemirror-model";
import type { Transaction } from "prosemirror-state";
import {
  authorEditorTransaction,
  editorBlocksToDocument,
  editorTransactionAuthors,
  editorTransactionBlocks,
  editorTransactionSteps,
  editorTransactionTextTargets,
  forgetEditorBlock,
  initializeEditor,
  readEditor,
  readEditorBlock,
  readEditorSiblings,
  readEditorTexts,
  equalEditorStatus,
  spliceEditorTextBindings,
  type EditorField,
  type EditorProjection,
  type EditorState,
  type EditorStatus,
  type EditorTransaction,
  type Inline,
} from "./editor";
import type { NativeEditorStructure } from "./editor-extension";
import { Script, type ScriptWrite } from "./script";
import type { DocChange, PlanToken as Token } from "@estifanos-sh/convex-embedded/browser";

type TreeNode = { id: Token; positionId: Token; parentNodeId: Token | null; value: unknown };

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
  | { kind: "phase"; phase: string }
  | { kind: "commit-skipped" }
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
  write: ScriptWrite,
  port: {
    current?(): Node;
    /** Replace the inline content of the blocks named, by id; `null` when one is not a text block. */
    edit?(contents: ReadonlyMap<string, Inline>): Node | null;
    matches?(document: Block[]): boolean;
    replace(document: Block[]): Node;
    /** Remove and insert whole blocks. */
    restructure?(structure: NativeEditorStructure): Node;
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
  const dirtyMaps = new Set<string>();
  const insertedNodes = new Map<string, TreeNode>();
  const removedNodes = new Set<string>();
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
    // The full read that follows a fresh cursor covers the field as it stands, so the journal is
    // joined at the present rather than paged from its baseline.
    const baseline = changeCursor === null;
    try {
      if (baseline) {
        changeCursor = await field.change.capture();
      } else {
        let cursor = changeCursor;
        for (;;) {
          const page = await field.change.list({ paginationOpts: { numItems: 64, cursor } });
          for (const item of page.page) noteChange(item);
          cursor = page.continueCursor;
          if (page.isDone) break;
        }
        changeCursor = cursor;
      }
    } catch {
      if (baseline) changes = false;
      changeCursor = null;
      structuralDirty = true;
    }
    if (baseline) structuralDirty = true;
  };
  const noteChange = (item: DocChange<EditorProjection>) => {
    // A group this device authored is already on the page; only what arrived from elsewhere is
    // read back. The journal names the author, so an echo needs no counting to be told apart
    // from a remote change that landed in the same window.
    if (item.origin.type === "authoring" && item.origin.groupKind === "ordinary") return;
    const container = item.container.ref?.id.key;
    if (item.type === "container") return;
    if (container === undefined || state === undefined) {
      structuralDirty = true;
      return;
    }
    if (item.type === "text" || item.type === "textMark") dirtyTexts.add(container);
    else if (item.type === "map") dirtyMaps.add(container);
    else if (item.type === "tree" && container === state.tree?.key) {
      // A node that moved is removed from where it was and inserted where it is; one that
      // arrived is inserted; one that left is removed. Removing a node the page never had
      // removes nothing.
      const node = item.nodeId.key;
      removedNodes.add(node);
      if (item.value) insertedNodes.set(node, item.value);
      else insertedNodes.delete(node);
    } else structuralDirty = true;
  };
  const forgetChanges = () => {
    structuralDirty = false;
    dirtyTexts.clear();
    dirtyMaps.clear();
    insertedNodes.clear();
    removedNodes.clear();
  };
  const holdChanges = (
    texts: ReadonlySet<string>,
    structure: { inserted: Map<string, TreeNode>; removed: Set<string> },
  ) => {
    for (const container of texts) dirtyTexts.add(container);
    for (const [node, value] of structure.inserted) insertedNodes.set(node, value);
    for (const node of structure.removed) removedNodes.add(node);
    refreshRequested = true;
  };
  /**
   * The blocks a batch of journal items removed and inserted, read against `state`, or
   * `null` when the batch changed something the blocks tree does not describe — a block's own
   * type or props, a table, a node under a parent the page does not have.
   */
  const readStructure = async (
    inserted: Map<string, TreeNode>,
    removed: Set<string>,
    maps: ReadonlySet<string>,
  ): Promise<NativeEditorStructure | null> => {
    const byNode = new Map<string, string>();
    for (const [id, binding] of state.blocks) byNode.set(binding.id.key, id);
    const insertedMaps = new Set(
      [...inserted.values()].map((node) => (node.value as { id?: Token }).id?.key),
    );
    for (const map of maps) {
      if (insertedMaps.has(map)) continue;
      const known = [...state.blocks.entries()].find(([, binding]) => binding.map.key === map);
      if (!known || !removed.has(known[1].id.key)) return null;
    }
    const structure: NativeEditorStructure = { removed: [], inserted: [] };
    for (const node of removed) {
      const id = byNode.get(node);
      if (id === undefined) continue;
      forgetEditorBlock(state, id);
      byNode.delete(node);
      structure.removed.push(id);
    }
    const siblings = new Map<string | null, Promise<Token[]>>();
    const pending = new Map(inserted);
    while (pending.size > 0) {
      let placed = false;
      for (const [key, node] of pending) {
        const parentKey = node.parentNodeId?.key ?? null;
        const parent = parentKey === null ? null : byNode.get(parentKey);
        if (parentKey !== null && parent === undefined) continue;
        pending.delete(key);
        placed = true;
        const block = await readEditorBlock(field, state, node, parent ?? null);
        if (block === undefined) return null;
        byNode.set(key, block.id);
        const order = await (siblings.get(parentKey) ??
          siblings
            .set(parentKey, readEditorSiblings(field, state, node.parentNodeId))
            .get(parentKey)!);
        const at = order.findIndex((sibling) => sibling.key === key);
        if (at < 0) return null;
        const before =
          order
            .slice(at + 1)
            .map((sibling) => byNode.get(sibling.key))
            .find((sibling) => sibling !== undefined && !pending.has(sibling)) ?? null;
        structure.inserted.push({ block, parent: parent ?? null, before });
      }
      if (!placed) return null;
    }
    return structure;
  };
  const refresh = async (forceReplace = false) => {
    const current = revision;
    await noteChanges();
    if (closed) return;
    if (!forceReplace && !structuralDirty && changes && port.edit && port.restructure) {
      if (dirtyTexts.size + insertedNodes.size + removedNodes.size + dirtyMaps.size === 0) return;
      const texts = new Set(dirtyTexts);
      const inserted = new Map(insertedNodes);
      const removed = new Set(removedNodes);
      const maps = new Set(dirtyMaps);
      forgetChanges();
      // Input typed while the changed blocks were being read is not in what was read: patching
      // the page with it would take those keystrokes off the page. The reads are kept and the
      // patch waits for the next quiet moment.
      const overtaken = () =>
        current !== revision || localWrites > 1 || transactionBatch !== undefined;
      const structure = await readStructure(inserted, removed, maps);
      if (closed) return;
      if (structure === null) structuralDirty = true;
      else if (overtaken()) {
        holdChanges(texts, { inserted, removed });
        trace({ kind: "refresh", replaced: false, localWrites });
        return;
      } else {
        if (structure.inserted.length + structure.removed.length > 0)
          document = port.restructure(structure);
        for (const { block } of structure.inserted) {
          const text = state.texts.get(block.id);
          if (text) texts.delete(text.ref.key);
        }
        const contents = await readEditorTexts(field, state, texts);
        if (closed) return;
        if (overtaken()) {
          holdChanges(texts, { inserted: new Map(), removed: new Set() });
          trace({ kind: "refresh", replaced: false, localWrites });
          return;
        }
        const edited = contents.structural ? null : port.edit(contents.contents);
        if (edited !== null) {
          document = edited;
          trace({
            kind: "refresh",
            replaced: true,
            localWrites,
            blocks: structure.inserted.length + structure.removed.length + contents.contents.size,
          });
          return;
        }
        structuralDirty = true;
      }
    }
    forgetChanges();
    trace({ kind: "phase", phase: "read-start" });
    const snapshot = await readEditor(field);
    trace({ kind: "phase", phase: "read-done" });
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
    if (snapshot.state.tree === null) {
      if (document === undefined) replace(initialDocument);
      trace({ kind: "refresh", replaced: document === undefined, localWrites });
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
      refreshRequested = true;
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
    trace({ kind: "phase", phase: "bind" });
    // A field with no blocks tree yet is an empty document: nothing is authored for opening it.
    // Two devices opening a new document would otherwise each write a tree, and the cell
    // that names it keeps one; the other's first words would go with the tree that lost. The
    // first local edit writes the tree with the document as it stands then.
    refreshRequested = false;
    await refresh();
    trace({ kind: "phase", phase: "refreshed" });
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
      const [before, after] = editorTransactionBlocks(transaction);
      if (!editorTransactionAuthors(before, after)) {
        trace({ kind: "commit-skipped" });
        return;
      }
      if (state.tree === null) {
        // The field still has no tree unless another device wrote one meanwhile; then this
        // document is behind it and is replaced by the refresh the failure below runs.
        if ((await field.root.get({ key: "blocks" })) !== null) {
          throw new Error("Editor transaction is based on a document another device started");
        }
        // The document is written in the same bounded steps as any other change: the first one
        // creates the tree, and each later one stands on the blocks the previous step wrote.
        const [first, ...rest] = editorTransactionSteps(new Map(), after);
        const initial = new Script();
        initializeEditor(initial, editorBlocksToDocument(first?.[1] ?? after));
        await write(initial.edits);
        state = (await readEditor(field)).state;
        for (const [from, to] of rest) {
          const script = new Script();
          authorEditorTransaction(script, state, transaction, from, to);
          if (!script.empty) await write(script.edits);
          state = (await readEditor(field)).state;
        }
        // The batches behind this one stand on the tree just written, closing or not.
        refreshRequested = false;
        await refresh();
        error = null;
        return;
      }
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
      const steps = editorTransactionSteps(before, after);
      for (const [index, [from, to]] of steps.entries()) {
        // A later step stands on the blocks the previous one wrote, so it reads them back
        // first; the page is left alone until the whole change is in the field.
        if (index > 0) state = (await readEditor(field)).state;
        const script = new Script();
        const planned = authorEditorTransaction(script, state, transaction, from, to);
        if (script.empty) continue;
        const results = await write(script.edits);
        // The scalars this group wrote, named by the identities the mutation returned, are what
        // the next group anchors on, whether or not the refresh that follows patches anything: a
        // refresh that finds nothing else to do, or is overtaken by more input, leaves the
        // bindings as they are.
        spliceEditorTextBindings(state, script.resolve(planned, results));
      }
      trace({ kind: "phase", phase: "committed" });
      if (steps.length > 1) refreshRequested = true;
      trace({ kind: "phase", phase: "rebound" });
      if (textTargets === null || refreshRequested) {
        refreshRequested = false;
        await refresh();
      } else {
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
      localWrites--;
      scheduleRefresh();
    }
  };
  const clearCommitTimer = () => {
    if (commitTimer === undefined) return;
    clearTimeout(commitTimer);
    commitTimer = undefined;
  };
  // A function declaration: the status subscription above delivers its first value while this
  // is still being set up, and a batch never exists that early.
  function submitTransactionBatch(force = false) {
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
  }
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
