import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { Materialize } from "../../src/component/materialize";
import { Fields } from "../../src/component/merge/field";
import { bytesHash } from "../../src/lib/hash";
import { Frame } from "../../src/merge/frame";
import { hex } from "../../src/merge/identity";
import { Host, logged } from "../testkit/hosted";
import { delivery, FORGERIES, forge, settings, type Kind } from "../testkit/merge/history";
import { placement } from "../testkit/merge/placement";

const TABLE = "documents";
const ROW = "documents:hostile";

/** A value as JSON with every object's own keys sorted: equal values spell it alike. */
function canonical(value: unknown): string {
  return JSON.stringify(value, (_, held: unknown) =>
    typeof held === "bigint"
      ? `int64:${held}`
      : held instanceof ArrayBuffer
        ? `bytes:${hex(new Uint8Array(held))}`
        : held !== null && typeof held === "object" && !Array.isArray(held)
          ? Object.fromEntries(
              Object.keys(held)
                .toSorted()
                .map((key) => [key, (held as Record<string, unknown>)[key]]),
            )
          : held,
  );
}

/**
 * Admission accepts more than an honest author writes: a group concurrent with a retraction of
 * what it names, a move or a placement whose anchor left the field, and whatever a forgery of the
 * next group admission still takes. Over drawn histories, each next group sometimes replaced by a
 * drawn forgery and folded at drawn cuts, every fold completes — none meets an ordering operation
 * its order cannot place — and the field's arena renders what `State` renders of every group the
 * deployment admitted.
 */
test("every admitted history, forged and inert operations included, folds and renders as State does", async () => {
  let forged = 0;
  let folds = 0;
  await hegel.testAsync(async (tc) => {
    const { kind, frames } = delivery(tc, true);
    const ordered = placement(frames.map((frame) => Frame.decode(frame))).map(
      ({ frame }) => frame.bytes,
    );
    if (ordered.length === 0) return;
    const host = new Host();
    const at = { table: TABLE, rowId: ROW, field: kind };
    const push = async (frame: Uint8Array, index: number): Promise<boolean> => {
      const payload = frame.slice().buffer;
      const hash = await bytesHash(payload);
      let actor: Uint8Array;
      try {
        actor = Frame.decode(frame).actor;
      } catch {
        return false;
      }
      const pushed = await host
        .push([
          {
            effectId: `effect-${index}`,
            actorId: hex(actor),
            ...at,
            kind: kind satisfies Kind,
            payload,
            hash,
            intent: { op: "merge", updateHash: hash },
          },
        ])
        .catch(() => undefined);
      return pushed?.result.outcome === "applied";
    };
    const accepted: Uint8Array[] = [];
    for (const [index, frame] of ordered.entries()) {
      if (tc.draw(gs.booleans())) {
        const forgery = tc.draw(gs.sampledFrom(FORGERIES));
        const byte = tc.draw(gs.integers({ minValue: 0, maxValue: 255 }));
        const attempt = forge(frame, accepted, forgery, byte);
        if (forgery !== "none" && (await push(attempt, 2 * index + 1))) {
          forged += 1;
          accepted.push(attempt);
        }
      }
      if (await push(frame, 2 * index)) accepted.push(frame);
      if (tc.draw(gs.booleans())) {
        await host.fold(at);
        await host.folds();
        folds += 1;
      }
    }
    await host.fold(at);
    await host.folds();
    expect(await host.failed()).toEqual([]);
    if (accepted.length === 0) return;
    // Both are spelled inside the transaction: a value crossing out of it loses an own
    // `__proto__` key.
    const { read, rendered } = await host.convex.run(async (ctx) => {
      const fields = new Fields(ctx);
      const field = await fields.read(at);
      if (field === null) throw new Error("the deployment holds no field");
      const [row] = await new Materialize(ctx).read([{ table: TABLE, rowId: ROW, fields: [kind] }]);
      return {
        read: canonical(row?.values[kind]),
        rendered: canonical((await logged(ctx, field._id)).materialize(kind)),
      };
    });
    expect(read).toBe(rendered);
  }, settings(60));
  console.info(JSON.stringify({ forged, folds }));
  expect(forged).toBeGreaterThan(0);
}, 1_200_000);
