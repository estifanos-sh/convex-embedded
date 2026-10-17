import type { Id, Writer } from "../../sequence/id";
import { Collect } from "../../sequence/v2/collect";
import type { Run } from "../../sequence/v2/run";
import type { Text } from "../../sequence/v2/text";

/**
 * Collection as a causal event (architecture v2 §8.2, §8.3), at a text's head. A tombstone whose
 * delete and `named` watermark the floor has passed, and that no queued record names (`Named`), is
 * dropped: an entry of its own takes it out
 * of every view at its seq, and a record standing below reads through it (FIX 2). A dropped run is
 * purged once the floor has passed its drop and its `named` watermark, unless an override carries
 * it or names it (FIX 3): its children take its place, and it leaves. A walk passes over every
 * run the floor has not passed, so a batch walks only when its floor moved past the one its head
 * was swept at (`heads.swept`), and the runs retained then, which the floor keeps few (§8.2), bound
 * the work.
 */
/**
 * A run a drop may take, and the gap before it a queued insert may read through: from the visible
 * item it follows (`fresh`), or carried on from the due run before it in the same gap.
 */
export interface Due {
  readonly run: [Id, number];
  readonly gap: [Id, number][];
  readonly fresh: boolean;
}

export class Drops {
  /**
   * The tombstones the floor has passed, which a drop may take: each run's first id and length,
   * with the stretch before it back to the visible item it follows (that item, then every
   * tombstone between), where a queued insert's left origin would put the run in the gap its
   * placement reads through.
   */
  static due(this: void, text: Text, floor: number): Due[] {
    const order = text.order;
    const out: Due[] = [];
    let at = 0;
    /** The visible items before the last due run, and where it ended. */
    let rank = -1;
    let end = 0;
    for (;;) {
      const found = order.find(
        at,
        order.total,
        (summary) => summary.undropped > summary.visible,
        (run) =>
          !run.visible &&
          run.retracted === undefined &&
          run.dropped === undefined &&
          run.removed <= floor &&
          run.named <= floor,
        false,
      );
      if (found === undefined) break;
      const spot = order.seek(found);
      if (spot === undefined) break;
      const len = spot.run.len - spot.offset;
      // A run in the gap the last one stood in carries that gap on from where the last ended, so
      // each item between is read once however many due runs share the gap.
      const before = order.visibleBefore(found);
      const fresh = before !== rank;
      let from = end;
      const gap: [Id, number][] = [];
      if (fresh) {
        const visible = before > 0 ? order.seekVisible(before - 1) : undefined;
        if (visible !== undefined) gap.push([visible.id, 1]);
        from = visible === undefined ? 0 : visible.total + 1;
      }
      Drops.#items(text, from, found, gap);
      out.push({ run: [spot.id, len], gap, fresh });
      rank = before;
      end = found + len;
      at = end;
    }
    return out;
  }

  /** The items from position `from` up to `to`, as runs of ids, onto `out`. */
  static #items(this: void, text: Text, from: number, to: number, out: [Id, number][]): void {
    const order = text.order;
    for (let at = from; at < to;) {
      const spot = order.seek(at);
      if (spot === undefined) return;
      const len = Math.min(spot.run.len - spot.offset, to - at);
      out.push([spot.id, len]);
      at += len;
    }
  }

  /**
   * Take every writer's overrides and FIX 4 marks placed at or below `floor` out of `text` (§3.5):
   * no record standing on the floor frames them.
   */
  static expire(this: void, text: Text, floor: number): void {
    const writers = new Map<string, Writer>();
    for (const writer of [...text.overrides.writers(), ...text.marks.writers()])
      writers.set(writer.hex, writer);
    for (const writer of writers.values()) Collect.expire(text, writer, floor);
  }

  /** Drop `runs` at `seq`. */
  static drop(this: void, text: Text, runs: readonly [Id, number][], seq: number): void {
    for (const [first, len] of runs) Collect.drop(text.order, first, len, seq);
  }

  /**
   * Purge the dropped runs the floor has passed that no override holds; answers how many such
   * runs stay, held by an override or named past the floor.
   */
  static purge(this: void, text: Text, floor: number): number {
    const order = text.order;
    const held: Id[] = [];
    for (const override of text.overrides) {
      held.push(override.first);
      if (override.under.kind === "after") held.push(override.under.id);
    }
    const holds = (run: Run) => held.some((id) => run.offset(id) !== undefined);
    // A writer's frame reaches down to its overrides' floors, below the field's floor for a writer
    // that stood below it (§8.3): a run dropped past the lowest of them may still be read through.
    const reach = Math.min(floor, ...Array.from(text.overrides, (override) => override.pin));
    let stays = 0;
    let at = 0;
    for (;;) {
      const found = order.find(
        at,
        order.total,
        (summary) => summary.undropped < summary.total,
        (run) => run.dropped !== undefined && run.dropped <= floor,
        true,
      );
      if (found === undefined) break;
      const spot = order.seek(found);
      if (spot === undefined) break;
      const { run } = spot;
      if ((run.dropped ?? floor) <= reach && run.named <= floor && !holds(run)) {
        Collect.purge(order, spot.id, run.len);
        at = found;
      } else {
        stays += 1;
        at = found + run.len;
      }
    }
    return stays;
  }
}
