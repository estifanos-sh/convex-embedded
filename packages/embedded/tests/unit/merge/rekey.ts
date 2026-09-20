import { expect, test } from "vitest";

import { FieldEngine } from "../../../src/component/merge/engine";
import { claimedContextRoot } from "../../../src/merge/context";
import { decodeFrame } from "../../../src/merge/frame";
import { unhex } from "../../../src/merge/identity";
import { rekeyUpdate } from "../../../src/merge/rekey";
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
      authorContextRoot: unhex(claimedContextRoot(epoch, context)),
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
  const first = frame(3n, 1, 1n, []);
  const second = frame(3n, 2, 1n, [{ actor: actor(1), counter: 1n, height: 1n }]);
  const third = frame(3n, 1, 2n, [
    { actor: actor(1), counter: 1n, height: 1n },
    { actor: actor(2), counter: 1n, height: 2n },
  ]);
  const origin = new FieldEngine();
  origin.import(checkpoint([first, second, third]).buffer);

  const carried = rekeyUpdate(checkpoint([first, second, third]), 7n);
  const restored = new FieldEngine();
  restored.import(carried.buffer);

  expect(restored.groupHeights()).toEqual(origin.groupHeights());
  expect(restored.exportClock().epoch).toBe("7");
  expect(restored.exportClock().root).not.toBe(origin.exportClock().root);
  expect(restored.materialize("doc")).toEqual(origin.materialize("doc"));

  const lone = rekeyUpdate(first, 7n);
  expect(lone.length).toBe(first.length);
  expect(decodeFrame(lone).group.epoch).toBe("7");
  expect(rekeyUpdate(lone, 3n)).toEqual(first);
});
