import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { hashValue } from "../../src/lib/hash";
import { record } from "../../src/lib/record";
import { Writer, tables } from "../../src/runtime/database";
import { Ids } from "../../src/runtime/doc";
import { afterImages, ReadSet } from "../../src/runtime/push-envelope";
import { Hosting } from "../../src/runtime/hosting";
import { Staged } from "../../src/runtime/transaction";
import type { StoredDoc } from "../../src/storage/types";
import { FakeStore } from "../testkit/fake/store";
import { branded, localIdForIndex } from "../testkit/id";
import { settings } from "../testkit/merge/history";
import { Notes, schema, write, type Field, type NoteRow } from "../testkit/notes";

vi.setConfig({ testTimeout: 600_000 });

/**
 * No write is lost, and a replay commits only over what its device saw: two devices write rows
 * offline through the device runtime while the deployment's jobs lock rows and set fields, and the
 * devices replay in a drawn interleaving. A replay the application refuses on the deployment is
 * rejected and keeps nothing on the deployment; one whose read or written fields moved since its
 * device ran is a conflict that keeps the device's version as a `conflict` revision; any other
 * applies. The rows end as the applied writes and
 * jobs left them in commit order, and every replica lists the same revisions.
 */

const ROWS = 2;
const FIELDS: readonly Field[] = ["a", "b"];
const runtime = {
  schemaHash: "schema",
  moduleGraphHash: "modules",
  contractId: CURRENT_WIRE_CONTRACT_ID,
};
const layout = tables(schema.runtime);

type Queued = {
  mutationId: string;
  commitSeq: bigint;
  row: number;
  field: Field;
  value: number;
  /** The device's row when it wrote, which the replay must still find. */
  base: NoteRow;
  after: Record<string, unknown>;
  reads: unknown[];
};

type Revision = { origin: string; value?: unknown };

class Device {
  readonly replicaId: string;
  readonly view: Array<StoredDoc>;
  readonly queue: Queued[] = [];
  private seq = 0;

  constructor(
    readonly user: string,
    index: number,
    readonly hosted: readonly string[],
  ) {
    this.replicaId = (index + 1).toString(16).padStart(32, "0");
    this.view = hosted.map((_, row) => ({
      _id: localIdForIndex("notes", row + 1),
      _creationTime: 1,
      a: 0,
      b: 0,
      locked: false,
    }));
  }

  /** Runs the write through the device runtime; a write its own run refuses is never queued. */
  async write(row: number, field: Field, value: number): Promise<void> {
    const current = this.view[row];
    if (current === undefined) return;
    const store = new FakeStore({
      doc: {
        read: async (_table: string, id: string) => this.view.find((doc) => doc._id === id),
        version: { read: async () => 1 },
      },
      id: { read: async () => undefined },
    });
    const reads = new ReadSet(new Hosting(store, layout));
    const staged = new Staged();
    const db = new Writer(store, layout, new Ids(), staged, reads);
    try {
      await write(db, { id: branded("notes", current._id), field, value });
    } catch {
      return;
    }
    const [image] = afterImages(staged.batch(), layout);
    const after = image?.content === "value" ? record(image.value) : undefined;
    if (after === undefined) throw new Error("a write leaves its row");
    this.seq += 1;
    this.queue.push({
      mutationId: `${this.user}:${this.seq}`,
      commitSeq: BigInt(this.seq),
      row,
      field,
      value,
      base: note(current),
      after,
      reads: await reads.witnesses(),
    });
    this.view[row] = { ...current, ...after };
  }

  pull(rows: readonly NoteRow[]): void {
    if (this.queue.length > 0) return;
    rows.forEach((row, index) => {
      const current = this.view[index];
      if (current !== undefined) this.view[index] = { ...current, ...row };
    });
  }

  /** The replay of the queue front as the push endpoint takes it, local ids mapped to hosted. */
  async request(queued: Queued) {
    const hosted = this.hosted[queued.row] ?? "";
    return {
      kind: "mutation" as const,
      functionName: "notes:set",
      args: { id: hosted, field: queued.field, value: queued.value },
      replicaId: this.replicaId,
      commitSeq: queued.commitSeq,
      consumedSeq: 0n,
      mutationId: queued.mutationId,
      replayId: queued.mutationId,
      logicalFingerprint: queued.mutationId,
      runtime,
      resultHash: await hashValue(null),
      mutationTime: 1,
      randomSeed: "seed",
      inserts: [],
      reads: queued.reads.map((read) => {
        const { rowHash: _local, ...witness } = record(read) ?? {};
        return { ...witness, rowId: hosted };
      }),
      schedules: [],
      uploads: [],
      merge: [],
      revisionCheckpoints: [],
      afterImages: [{ content: "value", table: "notes", rowId: hosted, value: queued.after }],
    };
  }
}

function note(doc: StoredDoc | Record<string, unknown>): NoteRow {
  return { a: Number(doc.a), b: Number(doc.b), locked: doc.locked === true };
}

test("every replay commits only over what its device saw, and no write is lost", async () => {
  await hegel.testAsync(async (tc) => {
    const notes = new Notes();
    const hosted: string[] = [];
    for (let row = 0; row < ROWS; row += 1) hosted.push(await notes.run<string>("notes:seed", {}));
    const model: NoteRow[] = hosted.map(() => ({ a: 0, b: 0, locked: false }));
    const devices = [new Device("ada", 0, hosted), new Device("bo", 1, hosted)];
    let written = 0;

    const push = async (device: Device) => {
      const queued = device.queue.shift();
      if (queued === undefined) return;
      const server = model[queued.row];
      if (server === undefined) throw new Error("no such row");
      const moved =
        server.locked !== queued.base.locked || server[queued.field] !== queued.base[queued.field];
      const expected = server.locked ? "rejected" : moved ? "conflict" : "applied";
      const settled = await notes.run<{ outcome: string; revisions: Array<{ revId: string }> }>(
        "notes:push",
        { request: await device.request(queued) },
        device.user,
      );
      expect(settled.outcome, `${queued.mutationId} set ${queued.field}`).toBe(expected);
      if (expected === "applied") server[queued.field] = queued.value;
      // A write the application refused keeps nothing on the deployment, which may be denying
      // access; its device keeps it. A conflict keeps the device's version where it differs.
      if (expected !== "conflict") {
        expect(settled.revisions).toEqual([]);
        return;
      }
      if (
        server.a === queued.after.a &&
        server.b === queued.after.b &&
        server.locked === queued.after.locked
      ) {
        return;
      }
      const [revision] = settled.revisions;
      expect(settled.revisions).toHaveLength(1);
      // The device's version is kept on the deployment, readable by every replica.
      const listed = await notes.query<{ page: Array<Revision & { revId: string }> }>(
        "notes:list",
        { where: { id: hosted[queued.row] }, paginationOpts: { numItems: 64, cursor: null } },
        device.user,
      );
      expect(listed.page).toContainEqual(
        expect.objectContaining({ revId: revision?.revId, origin: expected, value: queued.after }),
      );
    };

    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 24 }));
    for (let step = 0; step < steps; step += 1) {
      const device = tc.draw(gs.sampledFrom(devices));
      const row = tc.draw(gs.integers({ minValue: 0, maxValue: ROWS - 1 }));
      const field = tc.draw(gs.sampledFrom(FIELDS));
      switch (tc.draw(gs.sampledFrom(["write", "write", "push", "job", "pull"] as const))) {
        case "write":
          written += 1;
          await device.write(row, field, written);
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
      const [ada, bo] = await Promise.all(
        devices.map((device) =>
          notes.query<{ page: Revision[] }>(
            "notes:list",
            { where: { id }, paginationOpts: { numItems: 64, cursor: null } },
            device.user,
          ),
        ),
      );
      expect(ada?.page).toEqual(bo?.page);
    }
  }, settings(60));
});
