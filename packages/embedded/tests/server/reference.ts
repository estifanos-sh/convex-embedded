import { expect, test } from "vitest";

import { bytesHash } from "../../src/lib/hash";
import { Clock } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { unhex } from "../../src/merge/identity";
import { Host, type Address, type MergeEffect } from "../testkit/hosted";

const ACTOR = "aabbccddeeff00112233445566778899";

/** The first group an actor authors for `at`: one text insert standing on nothing. */
async function first(at: Address, effectId: string): Promise<MergeEffect> {
  const group = new Uint8Array(24);
  group.set(unhex(ACTOR));
  const clock = new Clock(0n);
  const frame = new Frame(
    { groupId: group, epoch: 0n, authorContextRoot: unhex(clock.root), authorContext: [] },
    [{ type: "textInsert", address: null, after: null, text: new TextEncoder().encode("a") }],
  );
  const payload = frame.bytes.slice().buffer;
  const hash = await bytesHash(payload);
  return {
    effectId,
    actorId: ACTOR,
    ...at,
    kind: "text",
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}

test("a group authored for one field is refused by another as foreignField", async () => {
  const host = new Host();
  const own: Address = { table: "documents", rowId: "documents:own", field: "body" };
  const other: Address = { table: "documents", rowId: "documents:other", field: "body" };
  expect((await host.push([await first(own, "own:1")])).result.outcome).toBe("applied");

  await expect(host.push([await first(other, "other:1")])).rejects.toMatchObject({
    data: { code: "EMBEDDED_INADMISSIBLE", refusal: "foreignField" },
  });
  expect((await host.push([await first(own, "own:1")])).result.outcome).toBe("applied");
});
