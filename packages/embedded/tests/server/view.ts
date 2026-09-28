import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Fields } from "../../src/component/merge/field";
import { View } from "../../src/component/merge/view";
import type { AuthoredOperation } from "../../src/merge/operation";
import { KINDS, Writer, encoder, type Kind } from "../testkit/fold";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 1_800_000 });

const DEVICES = ["aabbccddeeff00112233445566778899", "99887766554433221100ffeeddccbbaa"];
const KEYS = ["a", "b", "c", "d"];

/** The folded field's value, and the view's where it answers. */
async function read(host: Host, at: Address) {
  return await host.convex.run(async (ctx) => {
    const field = await ctx.db.get(await host.fieldIdIn(ctx, at));
    if (field === null) throw new Error("field missing");
    const folded = (await new Fields(ctx).fold(field)).engine.materialize("doc");
    const view = await View.open(ctx, field);
    return { folded, viewed: await view?.value("map") };
  });
}

/** One device's containers under the root, and what each holds that it may still edit. */
interface Held {
  readonly id: Uint8Array;
  readonly kind: Kind;
  readonly key: string;
  /** A sequence's live elements, a tree's live nodes, a text's scalars. */
  readonly items: Uint8Array[];
}

const scalar = (operation: Uint8Array): Uint8Array => {
  const out = new Uint8Array(27);
  out.set(operation);
  return out;
};

/**
 * Over drawn histories — two devices concurrently publishing containers of every kind under the
 * root's keys, editing them, replacing and retracting those keys, and folds cut at drawn points —
 * the value the arena's view renders equals the folded field's, and the view answers every field
 * whose root reaches no tree.
 */
test("the arena's view of a doc is the folded field's value over drawn histories and fold cuts", async () => {
  let answered = 0;
  let reads = 0;
  let cuts = 0;
  await hegel.testAsync(async (tc) => {
    const at: Address = { table: "projects", rowId: "projects:view", field: "board" };
    const host = new Host();
    const writers = DEVICES.map((actor) => ({
      writer: new Writer(at, "doc", actor),
      held: [] as Held[],
    }));
    let trees = false;
    let pushed = false;
    const push = async (writer: Writer, build: Parameters<Writer["push"]>[1]) => {
      await writer.push(host, build);
      pushed = true;
    };
    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 48 }));
    for (let step = 0; step < steps; step += 1) {
      const device = writers[tc.draw(gs.integers({ minValue: 0, maxValue: 1 }))];
      if (device === undefined) throw new Error("no device");
      const { writer, held } = device;
      const action = tc.draw(gs.integers({ minValue: 0, maxValue: 9 }));
      const key = tc.draw(gs.sampledFrom(KEYS));
      const word = tc.draw(gs.sampledFrom(["x", "yy", "é", "𝄞z"]));
      if (action <= 1 && !pushed) continue;
      if (action === 0) {
        await host.fold(at);
        cuts += 1;
        continue;
      }
      if (action === 1) {
        const { folded, viewed } = await read(host, at);
        reads += 1;
        if (viewed !== undefined) {
          expect(viewed).toEqual(folded);
          answered += 1;
        } else expect(trees).toBe(true);
        continue;
      }
      if (action <= 3) {
        const kind = tc.draw(gs.sampledFrom(KINDS));
        if (kind === "tree") trees = true;
        // A key this device replaces retires what it published there, for this device's edits.
        device.held = held.filter((each) => each.key !== key);
        await push(writer, (id) => {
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
        continue;
      }
      if (action === 4) {
        device.held = held.filter((each) => each.key !== key);
        const retract = tc.draw(gs.booleans());
        await push(writer, () => [
          retract
            ? { type: "mapRetract", address: null, key: encoder.encode(key) }
            : {
                type: "mapAssign",
                address: null,
                key: encoder.encode(key),
                value: { kind: "string", value: word },
              },
        ]);
        continue;
      }
      if (held.length === 0) continue;
      const target = held[tc.draw(gs.integers({ minValue: 0, maxValue: held.length - 1 }))];
      if (target === undefined) continue;
      const address = target.id;
      const pick = (): Uint8Array | null =>
        target.items.length === 0 || tc.draw(gs.booleans())
          ? null
          : (target.items[
              tc.draw(gs.integers({ minValue: 0, maxValue: target.items.length - 1 }))
            ] ?? null);
      await push(writer, (id): AuthoredOperation[] => {
        switch (target.kind) {
          case "cell":
            return [{ type: "cellAssign", address, value: { kind: "string", value: word } }];
          case "count":
            return [{ type: "countAdd", address, delta: BigInt(action) - 6n }];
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
                    value: { kind: "bigint", value: BigInt(action) },
                  },
            ];
          case "text": {
            const after = pick();
            target.items.push(scalar(id(0)));
            return [{ type: "textInsert", address, after, text: encoder.encode(word) }];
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
            return [
              target.kind === "sequence"
                ? { type: "sequenceInsert", address, after, value: { kind: "string", value: word } }
                : {
                    type: "treeInsert",
                    address,
                    parent: null,
                    after,
                    value: { kind: "string", value: word },
                  },
            ];
          }
        }
      });
    }
    if (!pushed) return;
    const { folded, viewed } = await read(host, at);
    reads += 1;
    if (viewed === undefined) expect(trees).toBe(true);
    else {
      expect(viewed).toEqual(folded);
      answered += 1;
    }
    const [materialized] = await host.convex.query(api.protocol.materialize, {
      rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
    });
    expect(materialized?.values["board"]).toEqual(folded);
  }, settings(100));
  console.log(JSON.stringify({ reads, answered, cuts }));
  expect(answered).toBeGreaterThan(reads / 2);
});

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});
