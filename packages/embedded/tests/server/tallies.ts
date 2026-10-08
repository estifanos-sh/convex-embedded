import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import type { AuthoredOperation } from "../../src/merge/operation";
import { KINDS, Writer, encoder, type Kind } from "../testkit/fold";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 1_800_000 });

const DEVICES = ["aabbccddeeff00112233445566778899", "99887766554433221100ffeeddccbbaa"];
const KEYS = ["a", "b", "c", "d"];
const utf8 = new TextEncoder();

/** The JSON bytes `fits` counts for a projected value. */
function measured(value: unknown): number {
  if (Array.isArray(value))
    return 2 + value.length + value.reduce((sum, item) => sum + measured(item), 0);
  if (value instanceof ArrayBuffer) return Math.ceil(value.byteLength / 3) * 4 + 2;
  if (typeof value === "object" && value !== null)
    return Object.entries(value).reduce(
      (sum, [key, item]) => sum + utf8.encode(key).length + 4 + measured(item),
      2,
    );
  if (typeof value === "string") return utf8.encode(JSON.stringify(value)).length;
  return String(value).length;
}

/** The field's folded value, its root's tally, and the bytes of every tally its row keeps. */
async function read(host: Host, at: Address) {
  return await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, at);
    const folded = host.logged(fieldId).materialize("doc");
    const root = await ctx.db
      .query("tallies")
      .withIndex("by_fieldid_and_container", (q) => q.eq("fieldId", fieldId).eq("container", ""))
      .unique();
    return { folded, root, bytes: (await ctx.db.get(fieldId))?.bytes ?? 0 };
  });
}

interface Held {
  readonly id: Uint8Array;
  readonly kind: Kind;
  readonly key: string;
  readonly items: Uint8Array[];
}

const scalar = (operation: Uint8Array): Uint8Array => {
  const out = new Uint8Array(28);
  out.set(operation);
  return out;
};

/**
 * Over drawn histories — two devices concurrently publishing containers of every kind under a
 * doc's keys, editing, replacing and retracting them — the tallies each push leaves count the
 * root's live keys exactly, and the field's bytes never below what its value renders: so a field
 * they clear fits, and the push bounds nothing it would refuse.
 */
test("a field's tallies count its live keys exactly and its bytes from above over drawn histories", async () => {
  await hegel.testAsync(async (tc) => {
    const at: Address = { table: "projects", rowId: "projects:tallies", field: "board" };
    const host = new Host();
    const writers = DEVICES.map((actor) => ({
      writer: new Writer(at, "doc", actor),
      held: [] as Held[],
    }));
    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 32 }));
    for (let step = 0; step < steps; step += 1) {
      const device = writers[tc.draw(gs.integers({ minValue: 0, maxValue: 1 }))];
      if (device === undefined) throw new Error("no device");
      const { writer, held } = device;
      const action = tc.draw(gs.integers({ minValue: 2, maxValue: 9 }));
      const key = tc.draw(gs.sampledFrom(KEYS));
      const word = tc.draw(gs.sampledFrom(["x", "yy", "é", "𝄞z", 'q"\n']));
      if (action <= 3) {
        const kind = tc.draw(gs.sampledFrom(KINDS));
        device.held = held.filter((each) => each.key !== key);
        await writer.push(host, (id) => {
          const created = id(0);
          device.held.push({ id: created, kind, key, items: [] });
          return [
            { type: "containerCreate", kind: KINDS.indexOf(kind) },
            {
              type: "mapAssign",
              address: null,
              key: encoder.encode(key),
              value: { kind: "container", operationId: created },
            },
          ];
        });
      } else if (action === 4) {
        device.held = held.filter((each) => each.key !== key);
        const retract = tc.draw(gs.booleans());
        await writer.push(host, () => [
          retract
            ? { type: "mapRetract", address: null, key: encoder.encode(key) }
            : {
                type: "mapAssign",
                address: null,
                key: encoder.encode(key),
                value: { kind: "string", value: word },
              },
        ]);
      } else {
        const target =
          held.length === 0
            ? undefined
            : held[tc.draw(gs.integers({ minValue: 0, maxValue: held.length - 1 }))];
        if (target === undefined) continue;
        const address = target.id;
        const pick = (): Uint8Array | null =>
          target.items.length === 0 || tc.draw(gs.booleans())
            ? null
            : (target.items[
                tc.draw(gs.integers({ minValue: 0, maxValue: target.items.length - 1 }))
              ] ?? null);
        await writer.push(host, (id): AuthoredOperation[] => {
          switch (target.kind) {
            case "cell":
              return [{ type: "cellAssign", address, value: { kind: "string", value: word } }];
            case "count":
              return [{ type: "countAdd", address, delta: BigInt(action) * 997n - 6000n }];
            case "set":
              return [
                {
                  type: action % 3 === 0 ? "setRetract" : "setAdd",
                  address,
                  value: { kind: "string", value: word },
                },
              ];
            case "map":
              return [
                action % 3 === 0
                  ? { type: "mapRetract", address, key: encoder.encode(key) }
                  : {
                      type: "mapAssign",
                      address,
                      key: encoder.encode(key),
                      value: { kind: "string", value: word },
                    },
              ];
            case "text": {
              const anchor = pick();
              if (anchor !== null && action === 5) {
                target.items.splice(target.items.indexOf(anchor), 1);
                return [{ type: "textRetract", address, scalarIds: [anchor] }];
              }
              target.items.push(scalar(id(0)));
              return [{ type: "textInsert", address, after: anchor, text: encoder.encode(word) }];
            }
            case "sequence":
            case "tree": {
              const element = pick();
              if (element !== null && action === 5) {
                target.items.splice(target.items.indexOf(element), 1);
                return [
                  target.kind === "sequence"
                    ? { type: "sequenceRetract", address, elementId: element }
                    : { type: "treeRetract", address, nodeId: element },
                ];
              }
              const after = pick();
              if (element !== null && action === 6 && after !== element) {
                return [
                  target.kind === "sequence"
                    ? { type: "sequenceMove", address, elementId: element, after }
                    : { type: "treeMove", address, nodeId: element, parent: null, after },
                ];
              }
              target.items.push(id(0));
              const value = { kind: "string", value: word.repeat(action * 20) } as const;
              return [
                target.kind === "sequence"
                  ? { type: "sequenceInsert", address, after, value }
                  : { type: "treeInsert", address, parent: null, after, value },
              ];
            }
          }
        });
      }
      const { folded, root, bytes } = await read(host, at);
      const rendered = typeof folded === "object" && folded !== null ? folded : {};
      expect(root?.keys ?? 0).toBe(Object.keys(rendered).length);
      expect(2 + bytes).toBeGreaterThanOrEqual(measured(folded));
    }
  }, settings(100));
});

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});
