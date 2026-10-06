import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { bytesHash } from "../../src/lib/hash";
import { record } from "../../src/lib/record";
import { Clock } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { hex, unhex } from "../../src/merge/identity";
import { Host, type Address, type MergeEffect } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { Carrier, finalLineage } from "../testkit/merge/lineage";
import { groupId } from "../testkit/typist";

vi.setConfig({ testTimeout: 1_800_000 });

type Kind = "count" | "text";

const encoder = new TextEncoder();

/** The value a field of `kind` renders holding `groups` of the law's groups. */
const holding = (kind: Kind, groups: number) => (kind === "count" ? groups : "l".repeat(groups));

/**
 * One device writing a field as a device does: each group carries its context as a witness
 * against a base group, the device's own previous group or the one placed highest, which the
 * deployment reads back from what it stored when that group landed.
 */
class Device {
  readonly #actor: Uint8Array;
  #counter = 0n;
  readonly #clock: Clock;

  constructor(
    readonly at: Address,
    readonly actorId: string,
    lineage: Uint8Array,
  ) {
    this.#actor = unhex(actorId);
    this.#clock = new Clock(lineage);
  }

  /** Stands later groups on `frame`, another device's group the deployment delivered. */
  see(frame: Frame): void {
    this.#clock.advance(frame.group, frame.root, frame.witness);
  }

  async add(kind: Kind): Promise<{ effect: MergeEffect; frame: Frame }> {
    const frame = new Frame(
      {
        groupId: groupId(this.#actor, this.#counter),
        authorContextRoot: unhex(this.#clock.root),
        witness: this.#clock.witness(hex(this.#actor)),
      },
      [
        kind === "count"
          ? { type: "countAdd", address: null, delta: 1n }
          : { type: "textInsert", address: null, after: null, text: encoder.encode("l") },
      ],
    );
    if (this.#clock.advance(frame.group, frame.root, frame.witness) === undefined)
      throw new Error("the group did not place");
    this.#counter += 1n;
    const payload = frame.bytes.slice().buffer;
    const hash = await bytesHash(payload);
    return {
      frame,
      effect: {
        effectId: `${this.actorId}:${this.#counter}`,
        actorId: this.actorId,
        ...this.at,
        kind,
        payload,
        hash,
        intent: { op: "merge", updateHash: hash },
      },
    };
  }
}

/**
 * Law: every group a device authors on what it has seen lands, and the field holds every group
 * it placed. Drawn devices add to one count, or type into one text, a group a push, each standing on the groups delivered
 * to it so far as a witness against a base group, while the deployment's scheduled work (folds,
 * state images, collection) runs between drawn pushes: every push applies, and after it the
 * hosted value counts every group applied. Before each lands, the cut a replay of it diffs
 * against reads as everything its author had seen.
 */
test("groups authored as witnesses on a base group all land, whatever runs between", async () => {
  await hegel.testAsync(async (tc) => {
    const kind = tc.draw(gs.sampledFrom(["count", "text"] as const));
    const at: Address = { table: "documents", rowId: "documents:typed", field: kind };
    const host = new Host();
    const lineage = await finalLineage(at.table, at.rowId, at.field);
    // The deployment holds each group under the field's lineage, which its root binds.
    const carrier = new Carrier();
    const devices = Array.from(
      { length: tc.draw(gs.integers({ minValue: 1, maxValue: 3 })) },
      (_, index) => new Device(at, (index + 1).toString(16).padStart(32, "0"), lineage),
    );
    const pushes = tc.draw(gs.integers({ minValue: 8, maxValue: 120 }));
    for (let push = 0; push < pushes; push += 1) {
      const device = devices[tc.draw(gs.integers({ minValue: 0, maxValue: devices.length - 1 }))];
      if (device === undefined) throw new Error("no device");
      const { effect, frame } = await device.add(kind);
      const cut = await host.convex.query(api.protocol.cut, {
        ...at,
        kind,
        update: carrier.update(new Uint8Array(effect.payload), lineage).buffer,
        indexes: [],
      });
      expect(cut.value, `cut of push ${push}`).toEqual(holding(kind, push));
      expect((await host.push([effect])).result.outcome, `push ${push}`).toBe("applied");
      for (const other of devices) if (other !== device) other.see(frame);
      if (tc.draw(gs.integers({ minValue: 0, maxValue: 7 })) === 0) await host.folds();
      const [read] = await host.convex.query(api.protocol.materialize, {
        rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
      });
      expect(record(read?.values)?.[at.field], `after push ${push}`).toEqual(
        holding(kind, push + 1),
      );
    }
  }, settings(20));
});
