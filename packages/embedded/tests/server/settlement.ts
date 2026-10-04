import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { bytesHash } from "../../src/lib/hash";
import { record } from "../../src/lib/record";
import { hex } from "../../src/merge/identity";
import { frame, OTHER } from "../testkit/merge/group";
import { settings } from "../testkit/merge/history";
import { Notes } from "../testkit/notes";

vi.setConfig({ testTimeout: 600_000 });

/**
 * One replica's replay of a write that inserts rows, where the device's run inserted other rows
 * than the deployment's: more, fewer, or of another table. The deployment's run wins: within each
 * table the device's inserts take the run's rows in order, a device row the run did not make is
 * named by no insert (the device drops it), and every row the run made is the deployment's, its
 * collaborative fields seeded by the deployment and named by its own id unless a device insert it
 * took names it by the device's.
 */

const runtime = {
  schemaHash: "schema",
  moduleGraphHash: "modules",
  contractId: CURRENT_WIRE_CONTRACT_ID,
};

type Table = "notes" | "cards";

function local(table: Table, ordinal: number): string {
  return `${table}|${(ordinal + 1).toString(16).padStart(32, "0")}`;
}

function request(
  tables: readonly Table[],
  args: { notes: number; cards: number; title: string },
  index = 0,
  merge: unknown[] = [],
) {
  const mutationId = `ada:${index}`;
  return {
    kind: "mutation" as const,
    functionName: "notes:file",
    args,
    replicaId: "1".padStart(32, "0"),
    commitSeq: BigInt(index + 1),
    consumedSeq: 0n,
    mutationId,
    replayId: mutationId,
    logicalFingerprint: mutationId,
    runtime,
    mutationTime: 1,
    randomSeed: "seed",
    inserts: tables.map((table, ordinal) => ({
      mutationId,
      ordinal,
      table,
      localId: local(table, ordinal),
    })),
    reads: [],
    schedules: [],
    uploads: [],
    merge,
    revisionCheckpoints: [],
    afterImages: [],
  };
}

/**
 * A device's group on `card`'s title, as a replay carries it. A run that does not write the title
 * never admits it, so only its bytes and identity need to hold.
 */
async function carried(card: string) {
  const payload = frame(
    OTHER,
    0n,
    [],
    [{ type: "countAdd", address: null, delta: 1n }],
  ).bytes.slice().buffer;
  const hash = await bytesHash(payload);
  return {
    effectId: `typed:${card}`,
    actorId: hex(OTHER),
    table: "cards",
    rowId: card,
    field: "title",
    kind: "text",
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}

/** A settlement without the rows it names, which a retry reads again. */
function verdict(settlement: unknown): unknown {
  const { authoritative: _rows, ...rest } = record(settlement) ?? {};
  return rest;
}

type Held = { notes: string[]; cards: Array<{ id: string; title: string; lineage: string }> };

test("a replay's inserts take the deployment's run's rows table by table, in order, and the run wins", async () => {
  await hegel.testAsync(async (tc) => {
    const notes = new Notes();
    const tables = tc.draw(gs.arrays(gs.sampledFrom(["notes", "cards"] as const), { maxSize: 4 }));
    const args = {
      notes: tc.draw(gs.integers({ minValue: 0, maxValue: 3 })),
      cards: tc.draw(gs.integers({ minValue: 0, maxValue: 3 })),
      title: tc.draw(gs.sampledFrom(["", "filed"])),
    };
    const settled = await notes.run("notes:push", { request: request(tables, args) }, "ada");
    expect(settled).toMatchObject({ outcome: "applied" });
    const held = await notes.run<Held>("notes:held", {});
    expect(held.notes).toHaveLength(args.notes);
    expect(held.cards).toHaveLength(args.cards);
    const made: Record<Table, string[]> = {
      notes: held.notes,
      cards: held.cards.map(({ id }) => id),
    };
    const taken: Record<Table, number> = { notes: 0, cards: 0 };
    const expected: Array<{ ordinal: number; table: Table; id: string }> = [];
    for (const [ordinal, table] of tables.entries()) {
      const id = made[table][taken[table]];
      taken[table] += 1;
      if (id !== undefined) expected.push({ ordinal, table, id });
    }
    expect(record(settled)?.inserts).toEqual(expected);
    for (const card of held.cards) {
      expect(card.title).toBe(args.title);
      const took = expected.find(({ id }) => id === card.id);
      expect(card.lineage).toBe(took === undefined ? card.id : local("cards", took.ordinal));
    }
    const retried = await notes.run("notes:push", { request: request(tables, args) }, "ada");
    expect(verdict(retried)).toEqual(verdict(settled));

    // A later replay carries a group on a card's title, and the run writes no title: the run
    // wins, so the group is not admitted, and the settlement acknowledges no effect.
    const [card] = held.cards;
    if (card === undefined) return;
    const skipped = await notes.run(
      "notes:push",
      {
        request: request([], { notes: 0, cards: 0, title: "" }, 1, [await carried(card.id)]),
      },
      "ada",
    );
    expect(skipped).toMatchObject({ outcome: "applied", merge: [] });
    const after = await notes.run<Held>("notes:held", {});
    expect(after.cards.find(({ id }) => id === card.id)?.title).toBe(args.title);
  }, settings(40));
});
