/**
 * Which Loro session belongs to which row, and what may be carried out of a retiring one.
 *
 * @remarks
 * A replicated insert holds a provisional row id only until its push is acknowledged. The handle
 * addressing that id is then closed and reopened under the durable one, and whatever was typed in
 * between belongs to a session nobody will read again — `client.mutation` is local-first, so a
 * write that never settled never reached local storage either and those operations exist only in
 * memory. Carrying them across that rebind is the difference between a rename and a data loss.
 *
 * The one thing this must never do is carry them into a different document. Sameness is therefore
 * established from the row each session was opened against, not from the causal history: the peer
 * a session mints is its own, so the replacement holding operations under it proves only that some
 * of them landed, which is exactly the case where nothing needs carrying. When nothing landed —
 * the case that matters — the histories of the same empty field and of an unrelated empty field
 * are identical, and no test over them can tell the two apart.
 *
 * @packageDocumentation
 */
import type { LoroDoc } from "loro-crdt";

const sessionRows = new WeakMap<LoroDoc, string>();

/** Record the row `doc` was opened against. Every session, including each rewind's replacement. */
export function rememberSessionRow(doc: LoroDoc, rowId: string): void {
  sessionRows.set(doc, rowId);
}

/** What {@link carrySessionEdits} needs from the client, kept injectable so it can be tested. */
export interface CarrySessionDeps {
  /** Offer `update` to `rowId` through the field's own authorized apply mutation. */
  apply(rowId: string, update: Uint8Array): Promise<void>;
  /** True when `rowId` still names a document this client can read. */
  isLive(rowId: string): Promise<boolean>;
}

/**
 * Move the operations `from` authored past durable state into `to`, and make them durable.
 *
 * Does nothing unless the two sessions are the same field. When they are not — the reader moved to
 * another document — the retiring session keeps its operations and the document it belongs to
 * keeps them too, because splicing one document's text into another is not a recovered edit.
 */
export async function carrySessionEdits(
  from: LoroDoc,
  to: LoroDoc,
  rowId: string,
  deps: CarrySessionDeps,
): Promise<void> {
  if (!(await isSameField(from, to, rowId, deps))) return;
  const peer = from.peerIdStr;
  const durable = to.oplogVersion().toJSON().get(peer) ?? 0;
  const authored = from.oplogVersion().toJSON().get(peer) ?? 0;
  if (durable >= authored) return;
  const update = from.export({ from: to.oplogVersion(), mode: "update" });
  to.import(update);
  // The field refuses an update that leaves its history unchanged, so an update the replacement
  // already held is never offered: `export` answers a well-formed but operation-free frame when
  // the frontier it is given already covers the source.
  if ((to.oplogVersion().toJSON().get(peer) ?? 0) <= durable) return;
  try {
    await deps.apply(rowId, update);
  } catch (error) {
    // The retiring session's writes are still draining when its replacement hydrates, so the store
    // can already hold these operations while the replacement's frontier does not show them. That
    // refusal reports the edits are durable; reporting it would instead rewind the live document.
    if (!isUnauthoredUpdateRefusal(error)) throw error;
  }
}

async function isSameField(
  from: LoroDoc,
  to: LoroDoc,
  rowId: string,
  deps: CarrySessionDeps,
): Promise<boolean> {
  const origin = sessionRows.get(from);
  if (origin === undefined) {
    // A session this module did not open carries no provenance, so the only witness left is the one
    // the documents themselves hold: the replacement already carries operations authored under this
    // peer, which every session mints fresh and no unrelated document can have seen.
    return to.oplogVersion().toJSON().get(from.peerIdStr) !== undefined;
  }
  if (origin === rowId) return true;
  // The row id changed. Either this row traded the provisional id it held before its insert was
  // acknowledged for its durable one — the same field under a new name — or the reader moved to a
  // different document, which is still there. Only the first may be carried.
  if (!isAncestorOf(to, from)) return false;
  return !(await deps.isLive(origin));
}

/**
 * True when `earlier` holds no operation `later` has not already seen.
 *
 * A document opened on the same field is hydrated from the history the retiring session was sitting
 * on, so it cannot be ahead of it except on the retiring session's own peer. An unrelated document
 * that anyone has ever typed into is, which makes this a cheap refusal for the common case of the
 * reader simply moving to another document.
 */
function isAncestorOf(earlier: LoroDoc, later: LoroDoc): boolean {
  const seen = later.oplogVersion().toJSON();
  for (const [peer, counter] of earlier.oplogVersion().toJSON()) {
    if ((seen.get(peer) ?? 0) < counter) return false;
  }
  return true;
}

function isUnauthoredUpdateRefusal(error: unknown): boolean {
  return (
    error instanceof Error && error.message.includes("must carry at least one authored operation")
  );
}
