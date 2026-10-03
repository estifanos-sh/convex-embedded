import { describe, expect, test } from "vitest";

import { FieldEngine } from "../../../src/component/merge/engine";
import { Clock } from "../../../src/merge/clock";
import { Checkpoint, Frame, UNSCOPED_LINEAGE } from "../../../src/merge/frame";
import { unhex } from "../../../src/merge/identity";

const encoder = new TextEncoder();

/** One actor's groups, each standing on everything this author has seen. */
class Author {
  readonly #actor: Uint8Array;
  readonly clock = new Clock(0n, UNSCOPED_LINEAGE);
  #counter = 0n;

  constructor(actorId: string) {
    this.#actor = unhex(actorId);
  }

  next(key: string): Frame {
    const groupId = new Uint8Array(24);
    groupId.set(this.#actor);
    new DataView(groupId.buffer).setBigUint64(16, this.#counter, false);
    const frame = new Frame(
      {
        groupId,
        epoch: 0n,
        authorContextRoot: unhex(this.clock.root),
        authorContext: this.clock.context.leaves,
      },
      [
        {
          type: "mapAssign",
          address: null,
          key: encoder.encode(key),
          value: { kind: "string", value: key },
        },
      ],
    );
    this.clock.advance(frame.group, frame.root, frame.context);
    this.#counter += 1n;
    return frame;
  }
}

const buffer = (frame: Frame): ArrayBuffer => frame.bytes.slice().buffer;
const clockOf = (engine: FieldEngine) =>
  JSON.parse(new TextDecoder().decode(engine.exportClock())) as { withheld: string[] };

/**
 * A delivery in which `late` arrives after the group standing on it, so that group is withheld
 * from its arrival until `late` does.
 */
function delivery() {
  const x = new Author("0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a");
  const y = new Author("0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b");
  const first = x.next("a");
  const late = x.next("b");
  const pending = x.next("c");
  const concurrent = y.next("d");
  const after = x.next("e");
  return { frames: [first, pending, concurrent, late, after], pending, late };
}

describe("withheld dependency bytes across publication cuts", () => {
  const { frames, pending, late } = delivery();
  const whole = new FieldEngine(0n);
  for (const frame of frames) whole.import(buffer(frame));

  test.each(frames.map((_, cut) => cut + 1))(
    "a checkpoint published after %i deliveries restores and resumes to the whole field",
    (cut) => {
      const source = new FieldEngine(0n);
      for (const frame of frames.slice(0, cut)) source.import(buffer(frame));
      const bytes = source.snapshot();
      if (bytes === null) throw new Error("snapshot missing");
      const withheld = cut >= 2 && cut < 4 ? [pending.group.id] : [];
      expect(clockOf(source).withheld).toEqual(withheld);
      expect(new Checkpoint(frames.slice(0, cut)).encode()).toEqual(bytes);

      // A fresh process holds the withheld bytes as withheld, and releases them when `late` lands.
      const restored = new FieldEngine(0n);
      restored.importCheckpoint(bytes.buffer, source.exportClock());
      expect(restored.held(pending.group.id)?.withheld ?? false).toBe(withheld.length > 0);
      expect(restored.snapshot()).toEqual(bytes);
      expect(clockOf(restored).withheld).toEqual(withheld);
      for (const frame of frames.slice(cut)) restored.import(buffer(frame));
      expect(restored.snapshot()).toEqual(whole.snapshot());
      expect(new Uint8Array(restored.exportClock())).toEqual(new Uint8Array(whole.exportClock()));
      expect(restored.materialize("doc")).toEqual(whole.materialize("doc"));
      expect(restored.held(late.group.id)?.withheld).toBe(false);
    },
  );

  test("a stored clock that withholds cannot be carried without the frame it withholds", () => {
    const source = new FieldEngine(0n);
    for (const frame of frames.slice(0, 2)) source.import(buffer(frame));
    expect(clockOf(source).withheld).toEqual([pending.group.id]);
    expect(
      Clock.extend(source.exportClock(), UNSCOPED_LINEAGE, [
        { group: late.group, epoch: late.epoch, root: late.root, context: late.context },
      ]),
    ).toBeUndefined();
  });

  test("a carried clock equals the clock of replaying the frames it was carried over", () => {
    const source = new FieldEngine(0n);
    source.import(buffer(frames[0] ?? pending));
    const carried = Clock.extend(
      source.exportClock(),
      UNSCOPED_LINEAGE,
      [late, pending, frames[2] ?? late, frames[4] ?? late].map((frame) => ({
        group: frame.group,
        epoch: frame.epoch,
        root: frame.root,
        context: frame.context,
      })),
    );
    const replayed = new FieldEngine(0n);
    for (const frame of [frames[0] ?? pending, late, pending, frames[2] ?? late, frames[4] ?? late])
      replayed.import(buffer(frame));
    expect(new Uint8Array(carried ?? new ArrayBuffer(0))).toEqual(
      new Uint8Array(replayed.exportClock()),
    );
  });
});
