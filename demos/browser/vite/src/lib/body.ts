/**
 * `documents.body` opened as a real structural Loro document and bound to BlockNote's ProseMirror
 * view through the official `loro-prosemirror` plugins.
 *
 * @remarks
 * The editor and the handle share one `loro-crdt` runtime instance: `loro-crdt` is a peer
 * dependency of `loro-prosemirror`, Embedded never constructs a `LoroDoc` itself, and a pnpm
 * override resolves a single `prosemirror-model` so BlockNote's schema and the binding agree.
 *
 * @packageDocumentation
 */
import { createExtension } from "@blocknote/core";
import type { CollaborativeDocument } from "@estifanos-sh/convex-embedded/browser";
import { LoroDoc } from "loro-crdt";
import { LoroSyncPlugin, LoroUndoPlugin, redo, undo, type LoroDocType } from "loro-prosemirror";
import type { Node as ProsemirrorNode } from "prosemirror-model";
import { Plugin, type EditorState, type PluginKey, type Transaction } from "prosemirror-state";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { client } from "./client";
import { carrySessionEdits, rememberSessionRow } from "./session";
import { clearEditStash, readEditStash } from "./stash";

/** `LoroSyncPlugin` tags every ProseMirror-driven commit with this origin. */
const editorCommitOrigin = "loroSyncPlugin";
const commitDelayMs = 250;
const commitMaxLatencyMs = 1_500;

type CommitOptions = { message?: string; origin?: string; timestamp?: number } | null;

/** Coalesced commits for one document, plus the restore that hands the document back untouched. */
export interface CommitWindow {
  /** Commit whatever the window is holding right now. */
  flush(): void;
  /** Flush, then restore the document's own `commit`. */
  release(): void;
}

export function openBodyDocument(id: Id<"documents">) {
  return client.doc({
    apply: api.documents.bodyApply,
    args: { id },
    capability: api.documents.body,
    // The app supplies its own document. Embedded requires only `CollaborativeDocument`; Loro is
    // this demo's choice of implementation and is not structurally assignable, so it is named here.
    create: (): LoroDocType & CollaborativeDocument => {
      // Tag every session — the first and each rewind's replacement — with the row it was opened
      // against, so a retiring one can still be matched to the field it belongs to after the row
      // has traded its provisional id for a durable one.
      const doc = new LoroDoc() as LoroDocType & CollaborativeDocument;
      rememberSessionRow(doc, id);
      return doc;
    },
  });
}

export type BodyHandle = Awaited<ReturnType<typeof openBodyDocument>>;

/**
 * Coalesce the editor's own commits into one durable write per typing pause.
 *
 * `LoroSyncPlugin` commits once per ProseMirror transaction and the handle turns every local
 * update it observes into one `documents:bodyApply` mutation, so an uncoalesced burst costs one
 * round trip per keystroke. Only commits the plugin authored are held: every other caller —
 * `handle.flush()`, `handle.close()`, the undo manager — commits immediately and drains whatever
 * the window is still holding, so no fence can return while an edit sits in an open transaction.
 */
export function debounceEditorCommits(doc: LoroDocType): CommitWindow {
  const commit = doc.commit.bind(doc);
  let timer: number | undefined;
  let deadline: number | undefined;
  let held: CommitOptions | undefined;
  let holding = false;

  const flush = (): void => {
    if (timer !== undefined) window.clearTimeout(timer);
    timer = undefined;
    deadline = undefined;
    if (!holding) return;
    const options = held;
    holding = false;
    held = undefined;
    commit(options);
  };

  doc.commit = (options?: CommitOptions): void => {
    if (options?.origin !== editorCommitOrigin) {
      flush();
      commit(options);
      return;
    }
    held = options;
    holding = true;
    const now = performance.now();
    deadline ??= now + commitMaxLatencyMs;
    if (timer !== undefined) window.clearTimeout(timer);
    timer = window.setTimeout(flush, Math.max(0, Math.min(commitDelayMs, deadline - now)));
  };

  return {
    flush,
    release: () => {
      flush();
      delete (doc as { commit?: unknown }).commit;
    },
  };
}

/**
 * Move edits a retiring Loro session made but could not make durable into the session replacing it.
 *
 * The decision of whether the two sessions are the same field lives in `./session`, which is where
 * the reasoning about that question belongs; this binds it to the demo's own client.
 */
export async function carryPendingEdits(
  from: LoroDocType,
  to: LoroDocType,
  id: Id<"documents">,
): Promise<void> {
  await carrySessionEdits(from, to, id, {
    apply: async (rowId, update) => {
      await client.mutation(api.documents.bodyApply, {
        id: rowId as Id<"documents">,
        update: update.buffer.slice(
          update.byteOffset,
          update.byteOffset + update.byteLength,
        ) as ArrayBuffer,
      });
    },
    isLive: async (rowId) => {
      try {
        await client.query(api.documents.body, { id: rowId as Id<"documents"> });
        return true;
      } catch {
        // The authorization query answers for a row that exists, so anything else — the row the
        // push replaced, an id nothing resolves any more — is not a document the reader can go
        // back to. `isSameField` only reaches this once the replacement is already known to hold
        // nothing the retiring session has not seen, so a transient failure here cannot splice one
        // document's text into another that has any of its own.
        return false;
      }
    },
  });
}

/**
 * Offer back the operations a closing tab stashed for this row, and merge them into this session.
 *
 * The offer is the field's own authorized mutation, so the operations arrive under the identities
 * they were authored with rather than as new ones. The stash is cleared only once the store has
 * accepted them, or once this session proves it already held every one of them — a failure keeps
 * them, because a stash offered twice costs one refused mutation and a stash dropped early costs
 * the characters.
 */
export async function replayEditStash(doc: LoroDocType, id: Id<"documents">): Promise<void> {
  const update = readEditStash(id);
  if (update === undefined) return;
  const before = doc.oplogVersion().toJSON();
  doc.import(update);
  const after = doc.oplogVersion().toJSON();
  if (!carriesNewOperations(before, after)) {
    clearEditStash(id);
    return;
  }
  await client.mutation(api.documents.bodyApply, {
    id,
    update: update.buffer.slice(
      update.byteOffset,
      update.byteOffset + update.byteLength,
    ) as ArrayBuffer,
  });
  clearEditStash(id);
}

function carriesNewOperations(before: Map<string, number>, after: Map<string, number>): boolean {
  for (const [peer, counter] of after) {
    if (counter > (before.get(peer) ?? 0)) return true;
  }
  return false;
}

/**
 * BlockNote routes Mod-Z through `editor.undo()`, which prefers an extension keyed `yUndo` over
 * its own `history` extension; that key is the only dispatch point it offers, so the Loro undo
 * manager takes it and `history` is disabled by the caller. `prosemirror-history` would otherwise
 * invert recorded steps against a document a remote peer may already have moved underneath them.
 */
export function loroBodyExtension(doc: LoroDocType) {
  const sync = LoroSyncPlugin({ doc });
  return createExtension({
    key: "yUndo",
    prosemirrorPlugins: [sync, whileNodeMappingIsCurrent(LoroUndoPlugin({ doc }), sync)],
    redoCommand: redo,
    runsBefore: ["default"],
    undoCommand: undo,
  });
}

type SyncPluginMeta = { type?: string } | undefined;

/**
 * Run the undo plugin's per-transaction work only against a document `LoroSyncPlugin` has mapped.
 *
 * `LoroUndoPlugin` records the selection as a Loro cursor on every transaction, which requires the
 * selection's parent node to be in the sync plugin's node mapping; when it is not, `loro-prosemirror`
 * logs `Cannot find the loroNode` and the recorded selection is lost anyway. Two transactions
 * legitimately reach it before the mapping describes their document: the one `LoroSyncPlugin.init`
 * dispatches to install the mapping in the first place, and the one BlockNote's `uniqueID` extension
 * appends to stamp a new block — it runs at priority 10000, above every ordering slot BlockNote
 * offers an extension, so it lands before the sync plugin has seen the edit that created the block.
 * Both are followed immediately by a mapping refresh, so skipping them costs nothing.
 */
function whileNodeMappingIsCurrent(undoPlugin: Plugin, sync: Plugin): Plugin {
  const state = undoPlugin.spec.state;
  if (!state) return undoPlugin;
  const syncKey = sync.spec.key as PluginKey | undefined;
  let mapped: ProsemirrorNode | null = null;
  return new Plugin({
    ...undoPlugin.spec,
    state: {
      ...state,
      apply: (
        tr: Transaction,
        value: unknown,
        oldState: EditorState,
        newState: EditorState,
      ): unknown => {
        const type = (syncKey ? (tr.getMeta(syncKey) as SyncPluginMeta) : undefined)?.type;
        if (type === "doc-changed" || type === "update-state") mapped = newState.doc;
        if (oldState.doc !== mapped) return value;
        return state.apply(tr, value, oldState, newState) as unknown;
      },
    },
  });
}
