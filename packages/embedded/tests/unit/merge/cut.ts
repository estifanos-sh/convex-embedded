import { describe, expect, test } from "vitest";

import { FieldEngine } from "../../../src/component/merge/engine";
import { Clock } from "../../../src/merge/clock";
import { Frame, UNSCOPED_LINEAGE } from "../../../src/merge/frame";
import { unhex } from "../../../src/merge/identity";

const encoder = new TextEncoder();

/** One actor's groups, each standing on everything this author has seen. */
class Author {
  readonly #actor: Uint8Array;
  readonly clock = new Clock(UNSCOPED_LINEAGE);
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
    this.clock.advance(frame.group, frame.root, frame.witness);
    this.#counter += 1n;
    return frame;
  }
}

const buffer = (frame: Frame): ArrayBuffer => frame.bytes.slice().buffer;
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

  test("a carried clock equals the clock of replaying the frames it was carried over", () => {
    const source = new FieldEngine();
    source.import(buffer(frames[0] ?? pending));
    const replayed = new FieldEngine();
    for (const frame of [frames[0] ?? pending, late, pending, frames[2] ?? late, frames[4] ?? late])
      replayed.import(buffer(frame));
    const carried = Clock.extend(
      source.exportClock(),
      UNSCOPED_LINEAGE,
      [late, pending, frames[2] ?? late, frames[4] ?? late].map((frame) => ({
        group: frame.group,
        height: replayed.height(frame.group.id) ?? 0n,
      })),
    );
    expect(new Uint8Array(carried)).toEqual(new Uint8Array(replayed.exportClock()));
  });
});
