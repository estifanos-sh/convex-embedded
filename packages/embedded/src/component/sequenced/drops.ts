import { Id, type Writer } from "../../sequence/id";
import { Collect } from "../../sequence/v2/collect";
import type { Text } from "../../sequence/v2/text";
import type { Drop as DropLaw } from "../../../../../docs/spec/fields/drops.yaml";

/**
 * Collection as a causal event ({@link DropLaw}), at a text's head. A tombstone whose
 * delete and `named` watermark the floor has passed, and that no queued record names (`Named`), is
 * dropped: an entry of its own takes it out
 * of every view at its seq, and a record standing below reads through it. A dropped run is
 * purged once the floor has passed its drop and its `named` watermark, unless an override carries
 * it or names it: its children take its place, and it leaves. A walk passes over every
 * run the floor has not passed, so a batch walks only when its floor moved past the one its head
 * was swept at (`heads.swept`), and the runs retained then, which the floor keeps few, bound
 * the work. The purge walk descends into every dropped run the floor has not reached, so a head
 * keeps the least seq a run stands dropped at (`heads.droppedAt`) and no batch walks for a purge
 * below it.
 */
export class Drops {
  /**
   * The tombstones the floor has passed, which a drop may take: each run's first id and length,
   * appended to `walk`, which a walk cut by a load signal resumes from.
   */
  static due(this: void, text: Text, floor: number, walk: Walk): void {
    const order = text.order;
    for (;;) {
      const found = order.find(
        walk.at,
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
      walk.runs.push([spot.id, len]);
      walk.at = found + len;
    }
  }

  /**
   * Take every writer's overrides, own-authored-delete marks and own runs placed at or below
   * `floor` out of `text`: no record standing on the floor frames them.
   */
  static expire(this: void, text: Text, floor: number): void {
    const writers = new Map<string, Writer>();
    for (const writer of [
      ...text.overrides.writers(),
      ...text.marks.writers(),
      ...text.order.own.writers(),
    ])
      writers.set(writer.hex, writer);
    for (const writer of writers.values()) Collect.expire(text, writer, floor);
  }

  /** Drop `runs` at `seq`. */
  static drop(this: void, text: Text, runs: readonly [Id, number][], seq: number): void {
    for (const [first, len] of runs) Collect.drop(text.order, first, len, seq);
  }

  /**
   * The dropped runs the floor has passed that no override holds, appended to `walk` for
   * `Collect.purge` to take; `walk.stays` counts how many such runs stay, held by an override or
   * named past the floor. A purge changes no other run's own state, so the walk decides every run
   * on the order as it stands; `walk.least` is the least seq a run that stays is dropped at.
   */
  static purge(this: void, text: Text, floor: number, walk: Walk): void {
    const order = text.order;
    // A writer's frame reaches down to its overrides' floors, below the field's floor for a writer
    // that stood below it: a run dropped past the lowest of them may still be read through.
    const reach = Math.min(floor, text.overrides.least());
    for (;;) {
      const found = order.find(
        walk.at,
        order.total,
        (summary) => summary.undropped < summary.total,
        (run) => {
          if (run.dropped === undefined) return false;
          if (run.dropped <= floor) return true;
          walk.least = Math.min(walk.least, run.dropped);
          return false;
        },
        true,
      );
      if (found === undefined) break;
      const spot = order.seek(found);
      if (spot === undefined) break;
      const { run } = spot;
      if ((run.dropped ?? floor) <= reach && run.named <= floor)
        walk.pending.push([spot.id, run.len, run.dropped ?? floor]);
      else {
        walk.stays += 1;
        walk.least = Math.min(walk.least, run.dropped ?? floor);
      }
      walk.at = found + run.len;
    }
  }

  static span(this: void, runs: readonly [Id, number, number][]): [Id, number] | undefined {
    const [head] = runs;
    if (head === undefined) return undefined;
    let from = Number.POSITIVE_INFINITY;
    let to = 0;
    for (const [first, len] of runs) {
      from = Math.min(from, first.clock);
      to = Math.max(to, first.clock + len);
    }
    return [new Id(head[0].writer, from), to - from];
  }

  /** Purge each of a writer's `runs` the standing entries answer for and none names; the rest stay. */
  static decide(this: void, text: Text, walk: Walk, runs: readonly [Id, number, number][]): void {
    for (const [first, len, dropped] of runs)
      if (text.overrides.cover(first, len) && !text.overrides.names(first, len))
        walk.runs.push([first, len]);
      else {
        walk.stays += 1;
        walk.least = Math.min(walk.least, dropped);
      }
  }
}

/** Where a walk of a text's order stands, and what it found: it resumes after a load. */
export class Walk {
  at = 0;
  stays = 0;
  least = Number.POSITIVE_INFINITY;
  readonly runs: [Id, number][] = [];
  readonly pending: [Id, number, number][] = [];

  get writers(): [Id, number, number][][] {
    const by = new Map<string, [Id, number, number][]>();
    for (const run of this.pending) {
      const group = by.get(run[0].writer.hex);
      if (group === undefined) by.set(run[0].writer.hex, [run]);
      else group.push(run);
    }
    return [...by.values()];
  }
}
