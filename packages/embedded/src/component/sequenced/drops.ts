import type { Id, Writer } from "../../sequence/id";
import { Collect } from "../../sequence/v2/collect";
import type { Text } from "../../sequence/v2/text";

/**
 * Collection as a causal event (docs/laws/retention.md), at a text's head. A tombstone whose
 * delete and `named` watermark the floor has passed, and that no queued record names (`Named`), is
 * dropped: an entry of its own takes it out
 * of every view at its seq, and a record standing below reads through it. A dropped run is
 * purged once the floor has passed its drop and its `named` watermark, unless an override carries
 * it or names it: its children take its place, and it leaves. A walk passes over every
 * run the floor has not passed, so a batch walks only when its floor moved past the one its head
 * was swept at (`heads.swept`), and the runs retained then, which the floor keeps few, bound
 * the work.
 */
export class Drops {
  /** The tombstones the floor has passed, which a drop may take: each run's first id and length. */
  static due(this: void, text: Text, floor: number): [Id, number][] {
    const order = text.order;
    const out: [Id, number][] = [];
    let at = 0;
    for (;;) {
      const found = order.find(
        at,
        order.total,
        (summary) => summary.due <= floor && summary.undropped > summary.visible,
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
      out.push([spot.id, len]);
      at = found + len;
    }
    return out;
  }

  /**
   * Take every writer's overrides and own-authored-delete marks placed at or below `floor` out of
   * `text`: no record standing on the floor frames them.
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
    // A writer's frame reaches down to its overrides' floors, below the field's floor for a writer
    // that stood below it: a run dropped past the lowest of them may still be read through.
    const reach = Math.min(floor, text.overrides.least());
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
      if (
        (run.dropped ?? floor) <= reach &&
        run.named <= floor &&
        !text.overrides.names(run.first, run.len)
      ) {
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
