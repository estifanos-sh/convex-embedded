import { FieldEngine } from "../../../src/component/merge/engine";
import { Checkpoint, Frame, UNSCOPED_LINEAGE, Update } from "../../../src/merge/frame.js";
import { compareBytes, lineageKey, unhex } from "../../../src/merge/identity.js";

/** The prelude offsets of a frame's context root and field lineage. */
const ROOT_AT = 36;
const LINEAGE_AT = 68;

/** The canonical lineage key of a field on a row the deployment created: its final key. */
export const finalLineage = async (table: string, rowId: string, field: string) =>
  unhex(await lineageKey({ kind: "final", table, rowId, field }));

const scoped = (frame: Uint8Array, lineage: Uint8Array): Uint8Array => {
  const out = frame.slice();
  const named = out.subarray(LINEAGE_AT, LINEAGE_AT + 32);
  if (named.length === 32 && compareBytes(named, UNSCOPED_LINEAGE) === 0) {
    // The context root binds the field, so carrying a frame to another lineage re-derives it; a
    // root its leaves never digested to stays as forged.
    const { context, epoch, root } = Frame.decode(frame);
    out.set(lineage, LINEAGE_AT);
    if (context.root(epoch, UNSCOPED_LINEAGE) === root) {
      out.set(unhex(context.root(epoch, lineage)), ROOT_AT);
    }
  }
  return out;
};

/**
 * `update` with every unscoped frame naming `lineage` as its field's: history authored unscoped,
 * carried to the field a test delivers it to, as its author would have authored it there. A frame
 * authored for another field keeps naming it, and bytes that are not an update travel as they are.
 */
export function relineage(update: Uint8Array, lineage: Uint8Array): Uint8Array<ArrayBuffer> {
  let frames: readonly Frame[];
  try {
    frames = Update.decode(update).frames;
  } catch {
    return update.slice();
  }
  if (frames.length === 1 && frames[0]?.bytes.length === update.length) {
    return scoped(update, lineage).slice();
  }
  return new Checkpoint(frames.map((frame) => Frame.decode(scoped(frame.bytes, lineage)))).encode();
}

/**
 * The hosted field `updates` were pushed to, as a component engine: scoped to the lineage their
 * groups name, which the deployment admitted them under, or unscoped when there are none.
 */
export function hostedOf(updates: readonly ArrayBuffer[], epoch = 0n): FieldEngine {
  const [update] = updates;
  if (update === undefined) return new FieldEngine(epoch);
  const [frame] = Update.decode(new Uint8Array(update)).frames;
  return new FieldEngine(epoch, frame?.lineage ?? UNSCOPED_LINEAGE);
}
