import { readFileSync } from "node:fs";

import { describe, expect, test } from "vitest";

import { FieldEngine } from "../../../src/component/merge/engine";
import { Context } from "../../../src/merge/clock";
import { Checkpoint, Frame, Update } from "../../../src/merge/frame";
import { unhex } from "../../../src/merge/identity";
import { GroupAuthor } from "../../testkit/merge/author";

const actor = (byte: number) => new Uint8Array(16).fill(byte);

function frame(
  epoch: bigint,
  by: number,
  counter: bigint,
  context: Array<{ actor: Uint8Array; counter: bigint; height: bigint }>,
): Uint8Array {
  const groupId = new Uint8Array(24);
  groupId.set(actor(by));
  new DataView(groupId.buffer).setBigUint64(16, counter, false);
  const author = new GroupAuthor(
    {
      groupId,
      epoch,
      authorContextRoot: unhex(new Context(context).root(epoch)),
      authorContext: context,
    },
    "map",
  );
  author.mapAssign(null, `k${by}:${counter}`, { kind: "string", value: "v" });
  return new Uint8Array(author.finish().bytes);
}

function checkpoint(frames: Uint8Array[]): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(
    new ArrayBuffer(frames.reduce((sum, each) => sum + 4 + each.length, 0)),
  );
  let at = 0;
  for (const each of frames) {
    new DataView(out.buffer).setUint32(at, each.length, false);
    out.set(each, at + 4);
    at += 4 + each.length;
  }
  return out;
}

test("a rekeyed checkpoint imports at the new epoch with the heights the origin placed", () => {
  const first = frame(3n, 1, 0n, []);
  const second = frame(3n, 2, 0n, [{ actor: actor(1), counter: 0n, height: 1n }]);
  const third = frame(3n, 1, 1n, [
    { actor: actor(1), counter: 0n, height: 1n },
    { actor: actor(2), counter: 0n, height: 2n },
  ]);
  const origin = new FieldEngine(3n);
  origin.import(checkpoint([first, second, third]).buffer);

  const carried = Update.decode(checkpoint([first, second, third])).rekey(7n);
  const restored = new FieldEngine(7n);
  restored.import(carried.buffer);

  const heights = (engine: FieldEngine) =>
    engine.groupHeights().map(({ groupId, height }) => ({ groupId, height }));
  expect(heights(restored)).toEqual(heights(origin));
  const clock = (engine: FieldEngine): { epoch: string; root: string } => {
    const { epoch, root } = JSON.parse(new TextDecoder().decode(engine.exportClock()));
    return { epoch, root };
  };
  expect(clock(restored).epoch).toBe("7");
  expect(clock(restored).root).not.toBe(clock(origin).root);
  expect(restored.materialize("doc")).toEqual(origin.materialize("doc"));

  const lone = Update.decode(first).rekey(7n);
  expect(lone.length).toBe(first.length);
  expect(Frame.decode(lone).group.epoch).toBe("7");
  expect(Update.decode(lone).rekey(3n)).toEqual(first);
});

describe("hostile rekey cases", () => {
  test("a carried checkpoint refuses a root its leaves do not digest to", () => {
    const hostile = JSON.parse(
      readFileSync(
        new URL("../../../../../protocol/merge/hostile/rekey-laundered-root.json", import.meta.url),
        "utf8",
      ),
    ) as { checkpoint: string; prefix: number };
    const checkpoint = Checkpoint.decode(unhex(hostile.checkpoint));
    for (const epoch of [1n, 2n]) {
      expect(() => checkpoint.rekey(epoch)).toThrow(/contextMismatch/);
    }
    const honest = new Checkpoint(checkpoint.frames.slice(0, hostile.prefix));
    expect(honest.rekey(1n).encode()).toEqual(honest.encode());
  });
});
