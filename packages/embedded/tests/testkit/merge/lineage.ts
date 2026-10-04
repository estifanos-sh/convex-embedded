import { FieldEngine } from "../../../src/component/merge/engine";
import { Checkpoint, Frame, UNSCOPED_LINEAGE, Update } from "../../../src/merge/frame.js";
import { Clock } from "../../../src/merge/clock.js";
import { compareBytes, hex, lineageKey, unhex } from "../../../src/merge/identity.js";

/** The prelude offsets of a frame's context root and field lineage. */
const ROOT_AT = 28;
const LINEAGE_AT = 60;

/** The canonical lineage key of a field on a row the deployment created: its final key. */
export const finalLineage = async (table: string, rowId: string, field: string) =>
  unhex(await lineageKey({ kind: "final", table, rowId, field }));

/**
 * Frames carried to another field, as their author would have authored them there.
 *
 * A context root binds its field, and a frame alone cannot re-derive it: its witness names groups
 * only a reader holding them can rebuild the context from. So a carrier reads the frames it is
 * given in order, keeping each source field's clock, and digests every root it can resolve for the
 * target; a root its witness never resolved to stays as forged. An unscoped frame is carried to the
 * lineage given, and a frame authored for another field keeps naming it.
 */
export class Carrier {
  readonly #clocks = new Map<string, Clock>();

  /** One frame carried, or its bytes as they are when they are not a frame. */
  frame(bytes: Uint8Array, target?: Uint8Array): Uint8Array<ArrayBuffer> {
    let frame: Frame;
    try {
      frame = Frame.decode(bytes);
    } catch {
      return bytes.slice();
    }
    const unscoped = compareBytes(frame.lineage, UNSCOPED_LINEAGE) === 0;
    const lineage = unscoped && target !== undefined ? target : frame.lineage;
    const key = hex(frame.lineage);
    let clock = this.#clocks.get(key);
    if (clock === undefined) {
      clock = new Clock(frame.lineage);
      this.#clocks.set(key, clock);
    }
    const resolved = clock.missing(frame.witness)
      ? undefined
      : clock.advance(frame.group, frame.root, frame.witness);
    const out = bytes.slice();
    out.set(lineage, LINEAGE_AT);
    if (resolved !== undefined && !("refused" in resolved)) {
      out.set(unhex(resolved.context.root(lineage)), ROOT_AT);
    }
    return out;
  }

  /** Every frame of `update` carried, framed as it arrived. */
  update(bytes: Uint8Array, lineage?: Uint8Array): Uint8Array<ArrayBuffer> {
    let frames: readonly Frame[];
    try {
      frames = Update.decode(bytes).frames;
    } catch {
      return bytes.slice();
    }
    if (frames.length === 1 && frames[0]?.bytes.length === bytes.length) {
      return this.frame(bytes, lineage);
    }
    return new Checkpoint(
      frames.map((frame) => Frame.decode(this.frame(frame.bytes, lineage))),
    ).encode();
  }
}

/**
 * The hosted field `updates` were pushed to, as a component engine: scoped to the lineage their
 * groups name, which the deployment admitted them under, or unscoped when there are none.
 */
export function hostedOf(updates: readonly ArrayBuffer[]): FieldEngine {
  const [update] = updates;
  if (update === undefined) return new FieldEngine();
  const [frame] = Update.decode(new Uint8Array(update)).frames;
  return new FieldEngine(frame?.lineage ?? UNSCOPED_LINEAGE);
}
