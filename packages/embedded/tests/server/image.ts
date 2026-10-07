import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { IMAGE_FLOOR_BYTES } from "../../src/component/bounds";
import { Fields } from "../../src/component/merge/field";
import { bytesHash } from "../../src/lib/hash";
import { Frame } from "../../src/merge/frame";
import { hex } from "../../src/merge/identity";
import { Host } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { Overwrites } from "../testkit/overwrites";

// Images run only where a case runs them.
beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

const at = { table: "roots", rowId: "row-1", field: "doc" };

/** Pushes `frames` one group a commit, numbering their effects from `from`. */
async function push(host: Host, frames: readonly Uint8Array[], from = 0) {
  for (const [offset, frame] of frames.entries()) {
    const payload = frame.slice().buffer;
    const hash = await bytesHash(payload);
    await host.push([
      {
        effectId: `effect-${from + offset}`,
        actorId: hex(Frame.decode(frame).actor),
        ...at,
        kind: "doc",
        payload,
        hash,
        intent: { op: "merge", updateHash: hash },
      },
    ]);
  }
}

/** The blob naming the state image the field's newest checkpoint stands on, or `null`. */
async function image(host: Host): Promise<string | null> {
  return await host.convex.run(async (ctx) => {
    const fields = new Fields(ctx);
    const field = await fields.read(at);
    if (field === null) return null;
    return (await fields.checkpoint(field))?.imageBlobId ?? null;
  });
}

/**
 * Law: the first image is written by the push that brings the field's log to the image floor,
 * exactly: a log one byte short of it stands on the empty image (nothing scheduled runs here), and
 * one that reaches it stands on an image.
 */
test("the push that brings a log to the image floor writes the first image", async () => {
  await hegel.testAsync(async (tc) => {
    const reach = tc.draw(gs.booleans());
    const total = reach ? IMAGE_FLOOR_BYTES : IMAGE_FLOOR_BYTES - 1;
    const host = new Host();
    const writes = new Overwrites();
    const first = writes.sized(tc.draw(gs.integers({ minValue: 512, maxValue: total - 512 })));
    const second = writes.sized(total - first.length);
    await push(host, [first, second]);
    const got = await image(host);
    expect(got !== null, `total=${total}`).toBe(reach);
  }, settings(6));
}, 600_000);

/**
 * Law: a push schedules a state image only when one is due, so every scheduled image job writes
 * an image: over drawn pushes, each job run as soon as the push that scheduled it commits, the
 * jobs scheduled equal the images written.
 */
test("every scheduled image job writes an image", async () => {
  await hegel.testAsync(async (tc) => {
    const rounds = tc.draw(gs.integers({ minValue: 1, maxValue: 8 }));
    const host = new Host();
    const images = new Set<string>();
    for (const [index, frame] of new Overwrites().rounds(rounds).entries()) {
      await push(host, [frame], index);
      await host.convex.finishAllScheduledFunctions(vi.runAllTimers);
      const written = await image(host);
      if (written !== null) images.add(written);
    }
    const jobs = await host.convex.run(
      async (ctx) =>
        (await ctx.db.system.query("_scheduled_functions").collect()).filter((job) =>
          job.name.includes("image"),
        ).length,
    );
    expect(jobs, `rounds=${rounds}`).toBe(images.size);
  }, settings(6));
}, 600_000);
