/**
 * The characters a closing tab is still holding, put somewhere that survives it.
 *
 * @remarks
 * Everything between an editor keystroke and durable local storage is asynchronous — the commit
 * window's timer, the handle's write, the postMessage to the worker, the store transaction — and a
 * tab that is closing has no turns of the event loop left to spend on any of it. Flushing at
 * `pagehide` only starts that chain; it does not finish it. `localStorage` is the one durable store
 * a browser writes synchronously, so it is the only place the closing turn itself can leave
 * something behind, and this leaves the retiring session's own operations there in Loro's own
 * update encoding.
 *
 * What comes back is offered through the field's ordinary authorized mutation under the
 * `(peer, counter)` identities the operations were authored with, which is a retry of those
 * operations rather than a re-authoring of them. Re-offering an operation the store already holds
 * is therefore a no-op, and that is what lets the stash carry the whole session rather than only
 * the part durable state is provably missing: the closing turn cannot afford to ask what that part
 * is, and asking would cost more than sending it.
 *
 * @packageDocumentation
 */
import type { LoroDocType } from "loro-prosemirror";
import type { VersionVector } from "loro-crdt";

const stashPrefix = "convex-embedded.demo.body.";

/**
 * Persist, synchronously, whatever `doc` has authored since `from` that the tab is about to lose.
 *
 * Commits first: the demo coalesces editor commits over a typing pause, so the most recently typed
 * characters are still inside an open Loro transaction and are in no export until it closes.
 */
export function writeEditStash(rowId: string, doc: LoroDocType, from: VersionVector): void {
  doc.commit();
  const peer = doc.peerIdStr;
  if ((doc.oplogVersion().toJSON().get(peer) ?? 0) <= (from.toJSON().get(peer) ?? 0)) {
    clearEditStash(rowId);
    return;
  }
  try {
    globalThis.localStorage?.setItem(
      stashPrefix + rowId,
      encode(doc.export({ from, mode: "update" })),
    );
  } catch {
    // A stash that does not fit is a stash that is not written, which is where this started. The
    // alternative — evicting other rows' stashes to make room — would discard one document's
    // characters to save another's.
  }
}

/** Operations a previous tab left behind for `rowId`, still stashed. */
export function readEditStash(rowId: string): Uint8Array | undefined {
  try {
    const stored = globalThis.localStorage?.getItem(stashPrefix + rowId);
    return stored === null || stored === undefined ? undefined : decode(stored);
  } catch {
    return undefined;
  }
}

/** Forget `rowId`'s stash. Only ever called once its operations have been offered and accepted. */
export function clearEditStash(rowId: string): void {
  try {
    globalThis.localStorage?.removeItem(stashPrefix + rowId);
  } catch {
    // Nothing here is recoverable and nothing depends on it: a stash that outlives its replay is
    // re-offered next time and refused for changing no history.
  }
}

const chunkSize = 0x8000;

function encode(bytes: Uint8Array): string {
  let text = "";
  for (let index = 0; index < bytes.length; index += chunkSize) {
    text += String.fromCharCode(...bytes.subarray(index, index + chunkSize));
  }
  return btoa(text);
}

function decode(text: string): Uint8Array {
  const binary = atob(text);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
  return bytes;
}
