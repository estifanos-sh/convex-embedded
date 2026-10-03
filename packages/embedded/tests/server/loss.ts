import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { record } from "../../src/lib/record";
import { Writer, tables } from "../../src/runtime/database";
import { Ids } from "../../src/runtime/doc";
import { afterImages, ReadSet } from "../../src/runtime/push-envelope";
import { Staged } from "../../src/runtime/transaction";
import type { StoredDoc } from "../../src/storage/types";
import { FakeStore } from "../testkit/fake/store";
import { branded, localIdForIndex } from "../testkit/id";
import { settings } from "../testkit/merge/history";
import { Notes, schema, write, type Field, type NoteRow } from "../testkit/notes";

vi.setConfig({ testTimeout: 600_000 });

/**
 * Plain fields are plain Convex: a device runs a write on what it holds, and the deployment runs
 * the same mutation again on what it holds when the write syncs, and that run is the truth. Two
 * devices write rows offline, each holding a drawn subset of them, while the deployment's jobs
 * lock rows and set fields, and the devices replay in a drawn interleaving. Every replay the
 * handler accepts on the deployment applies over whatever the deployment holds, so the later sync
 * wins; a read-and-decide write (an increment, a refusal of a locked row) decides on the
 * deployment's rows; a write over rows the device never held reaches every row the deployment's
 * run reads. A replay the handler throws on is rejected and keeps nothing on the deployment. Each
 * applied settlement answers every row its device wrote as the deployment left it, so no
 * optimistic write outlives its settlement.
 */

const ROWS = 3;
const FIELDS: readonly Field[] = ["a", "b"];
const runtime = {
  schemaHash: "schema",
  moduleGraphHash: "modules",
  contractId: CURRENT_WIRE_CONTRACT_ID,
};
const layout = tables(schema.runtime);

type Step =
  | { kind: "set"; row: number; field: Field; value: number }
  | { kind: "touch"; row: number }
  | { kind: "sweep"; value: number };

type Queued = {
  mutationId: string;
  commitSeq: bigint;
  step: Step;
  /** Each row the device's run wrote, by index, as it left it. */
  written: Map<number, Record<string, unknown>>;
};

class Device {
  readonly replicaId: string;
  readonly view: Array<StoredDoc | undefined>;
  readonly queue: Queued[] = [];
  private seq = 0;

  constructor(
    readonly user: string,
    index: number,
    readonly hosted: readonly string[],
    held: readonly boolean[],
  ) {
    this.replicaId = (index + 1).toString(16).padStart(32, "0");
    this.view = hosted.map((_, row) =>
      held[row] === true
        ? { _id: localIdForIndex("notes", row + 1), _creationTime: 1, a: 0, b: 0, locked: false }
        : undefined,
    );
  }

  /** Runs the step on what the device holds; a step its own run refuses is never queued. */
  async run(step: Step): Promise<void> {
    const store = new FakeStore({
      doc: {
        read: async (_table: string, id: string) => this.view.find((doc) => doc?._id === id),
        version: { read: async () => 1 },
      },
      id: { read: async () => undefined },
    });
    const staged = new Staged();
    const reads = new ReadSet();
    const db = new Writer(store, layout, new Ids(), staged, reads);
    try {
      if (step.kind === "set") {
        const current = this.view[step.row];
        if (current === undefined) return;
        await write(db, {
          id: branded("notes", current._id),
          field: step.field,
          value: step.value,
        });
      } else if (step.kind === "touch") {
        const current = this.view[step.row];
        if (current === undefined) return;
        const row = await db.get("notes", branded("notes", current._id));
        if (row === null) return;
        await db.patch("notes", branded("notes", current._id), { b: Number(row.b) + 1 });
      } else {
        // The device's run reads only the rows it holds.
        for (const doc of this.view) {
          if (doc !== undefined && doc.locked !== true)
            await db.patch("notes", branded("notes", doc._id), { a: step.value });
        }
      }
    } catch {
      return;
    }
    expect(reads.witnesses()).toEqual([]);
    const written = new Map<number, Record<string, unknown>>();
    for (const image of afterImages(staged.batch(), layout)) {
      const after = image.content === "value" ? record(image.value) : undefined;
      const row = this.view.findIndex((doc) => doc?._id === image.rowId);
      if (after === undefined || row === -1) throw new Error("a write leaves a held row");
      written.set(row, after);
    }
    if (written.size === 0) return;
    this.seq += 1;
    this.queue.push({
      mutationId: `${this.user}:${this.seq}`,
      commitSeq: BigInt(this.seq),
      step,
      written,
    });
    for (const [row, after] of written) {
      const current = this.view[row];
      if (current !== undefined) this.view[row] = { ...current, ...after };
    }
  }

  /** Row sync replaces what the device holds, but never under a write still queued. */
  pull(rows: readonly NoteRow[]): void {
    if (this.queue.length > 0) return;
    rows.forEach((row, index) => {
      const current = this.view[index];
      if (current !== undefined) this.view[index] = { ...current, ...row };
    });
  }

  /** The replay of the queue front as the push endpoint takes it, local ids mapped to hosted. */
  request(queued: Queued) {
    const { step } = queued;
    const [functionName, args] =
      step.kind === "set"
        ? ["notes:set", { id: this.hosted[step.row], field: step.field, value: step.value }]
        : step.kind === "touch"
          ? ["notes:touch", { id: this.hosted[step.row] }]
          : ["notes:sweep", { value: step.value }];
    return {
      kind: "mutation" as const,
      functionName,
      args,
      replicaId: this.replicaId,
      commitSeq: queued.commitSeq,
      consumedSeq: 0n,
      mutationId: queued.mutationId,
      replayId: queued.mutationId,
      logicalFingerprint: queued.mutationId,
      runtime,
      mutationTime: 1,
      randomSeed: "seed",
      inserts: [],
      reads: [],
      schedules: [],
      uploads: [],
      merge: [],
      revisionCheckpoints: [],
      afterImages: [...queued.written].map(([row, value]) => ({
        content: "value" as const,
        table: "notes",
        rowId: this.hosted[row] ?? "",
        value,
      })),
    };
  }
}

/** The deployment's run of a step over the rows it holds, or `"rejected"` when the handler throws. */
function apply(model: NoteRow[], step: Step): "applied" | "rejected" {
  if (step.kind === "sweep") {
    for (const row of model) if (!row.locked) row.a = step.value;
    return "applied";
  }
  const row = model[step.row];
  if (row === undefined) throw new Error("no such row");
  if (step.kind === "touch") {
    row.b += 1;
    return "applied";
  }
  if (row.locked) return "rejected";
  row[step.field] = step.value;
  return "applied";
}

test("the deployment's run of every replay is the truth, and no optimistic write outlives it", async () => {
  await hegel.testAsync(async (tc) => {
    const notes = new Notes();
    const hosted: string[] = [];
    for (let row = 0; row < ROWS; row += 1) hosted.push(await notes.run<string>("notes:seed", {}));
    const model: NoteRow[] = hosted.map(() => ({ a: 0, b: 0, locked: false }));
    const holds = () => hosted.map(() => tc.draw(gs.booleans()));
    const devices = [new Device("ada", 0, hosted, holds()), new Device("bo", 1, hosted, holds())];
    let written = 0;

    const push = async (device: Device) => {
      const queued = device.queue.shift();
      if (queued === undefined) return;
      const expected = apply(model, queued.step);
      const settled = await notes.run<{
        outcome: string;
        authoritative: Array<{ rowId: string; fields?: Record<string, unknown> }>;
      }>("notes:push", { request: device.request(queued) }, device.user);
      expect(settled.outcome, `${queued.mutationId} ${queued.step.kind}`).toBe(expected);
      expect(settled).not.toHaveProperty("revisions");
      if (expected === "rejected") return;
      for (const row of queued.written.keys()) {
        const answered = settled.authoritative.find(({ rowId }) => rowId === hosted[row]);
        expect(answered?.fields, `${queued.mutationId} answers row ${row}`).toMatchObject(
          model[row] ?? {},
        );
      }
    };

    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 24 }));
    for (let step = 0; step < steps; step += 1) {
      const device = tc.draw(gs.sampledFrom(devices));
      const row = tc.draw(gs.integers({ minValue: 0, maxValue: ROWS - 1 }));
      const kind = tc.draw(
        gs.sampledFrom(["set", "set", "touch", "sweep", "push", "job", "pull"] as const),
      );
      switch (kind) {
        case "set": {
          written += 1;
          const field = tc.draw(gs.sampledFrom(FIELDS));
          await device.run({ kind: "set", row, field, value: written });
          break;
        }
        case "touch":
          await device.run({ kind: "touch", row });
          break;
        case "sweep":
          written += 1;
          await device.run({ kind: "sweep", value: written });
          break;
        case "push":
          await push(device);
          break;
        case "job": {
          const target = model[row];
          if (target === undefined) break;
          if (tc.draw(gs.booleans())) {
            target.locked = !target.locked;
            await notes.run("notes:job", { id: hosted[row], locked: target.locked });
          } else {
            written += 1;
            const field = tc.draw(gs.sampledFrom(FIELDS));
            target[field] = -written;
            await notes.run("notes:job", { id: hosted[row], field, value: -written });
          }
          break;
        }
        case "pull":
          device.pull(model);
          break;
      }
    }
    while (devices.some((device) => device.queue.length > 0)) {
      for (const device of devices) await push(device);
    }

    for (const [row, id] of hosted.entries()) {
      expect(await notes.run<NoteRow>("notes:read", { id })).toEqual(model[row]);
      for (const device of devices) {
        const listed = await notes.query<{ page: unknown[] }>(
          "notes:list",
          { where: { id }, paginationOpts: { numItems: 64, cursor: null } },
          device.user,
        );
        expect(listed.page).toEqual([]);
      }
    }
  }, settings(60));
});
