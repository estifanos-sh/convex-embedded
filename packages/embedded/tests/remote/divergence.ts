import { rm } from "node:fs/promises";
import { join } from "node:path";

import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { expect, test } from "vitest";

import schema from "../../../../demos/app/convex/schema";
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";
import { api } from "../fixture/convex/_generated/api";
import * as documents from "../fixture/convex/documents";
import * as replay from "../fixture/convex/replay";
import * as rev from "../fixture/convex/rev";
import type { Id } from "../fixture/convex/_generated/dataModel";
import { settings } from "../testkit/merge/history";
import { fixtureRemoteUrl } from "../testkit/remote";
import { waitUntil } from "../testkit/runtime";
import { Scratch } from "../testkit/scratch";

/**
 * Long-offline divergence against a real deployment, the two clauses the storage workload
 * (`crates/storage/tests/field/divergence.rs`) cannot reach without one: a branch the
 * application's handler refuses partway, and a field restored offline into a new epoch.
 */

const remoteUrl = fixtureRemoteUrl();
const list = makeFunctionReference<
  "query",
  { where: { id: string }; paginationOpts: { cursor: string | null; numItems: number } },
  { page: Array<{ revId: string; origin: string; status: string }> }
>("rev:list");
const page = { cursor: null, numItems: 64 };
// Hang guards only: every wait polls for the condition itself.
const SETTLE = 60_000;

type Summary = { _id: Id<"documents">; slug: string; title: string };

/** Devices and the deployment over a set of rows, each device naming a row by its own id. */
class Fleet {
  readonly hosted = new ConvexHttpClient(remoteUrl);
  readonly directories: string[];
  readonly clients: Array<ConvexEmbeddedClient | undefined>;
  /** `ids[device][row]`; the deployment's under `hostedIds[row]`. */
  readonly ids: Array<Array<Id<"documents">>>;
  readonly hostedIds: Array<Id<"documents">> = [];
  readonly stops: Array<() => void> = [];
  /** Every settlement each device's replication reported, in order. */
  readonly settled: Array<Array<Record<string, unknown>>>;

  constructor(devices: number) {
    this.directories = Array.from({ length: devices }, (_, device) =>
      Scratch.directory(`embedded-divergence-${device}-`),
    );
    this.clients = Array.from({ length: devices }, () => undefined);
    this.ids = Array.from({ length: devices }, () => []);
    this.settled = Array.from({ length: devices }, () => []);
  }

  get devices(): number[] {
    return this.directories.map((_, device) => device);
  }

  client(device: number): ConvexEmbeddedClient {
    const client = this.clients[device];
    if (client === undefined) throw new Error(`device ${device} is closed`);
    return client;
  }

  id(device: number, row: number): Id<"documents"> {
    const id = this.ids[device]?.[row];
    if (id === undefined) throw new Error(`device ${device} holds no row ${row}`);
    return id;
  }

  async open(device: number, online: boolean): Promise<ConvexEmbeddedClient> {
    await this.clients[device]?.close();
    const client = new ConvexEmbeddedClient({
      modules: { documents, replay, rev },
      path: join(this.directories[device] ?? "", "embedded.sqlite3"),
      schema,
      ...(online ? { url: remoteUrl } : {}),
    });
    await client.open();
    this.clients[device] = client;
    this.stops.push(
      client.trace.subscribe((span) => {
        for (const event of span.events)
          if (event.name === "settled") this.settled[device]?.push({ ...event.attributes });
      }),
    );
    if (online)
      for (const id of this.ids[device] ?? []) {
        this.stops.push(client.watch(api.documents.read, { id }).onUpdate(() => undefined));
        this.stops.push(
          client.watch(list, { where: { id }, paginationOpts: page }).onUpdate(() => undefined),
        );
      }
    return client;
  }

  /** `rows` rows device 0 creates under `slug`, held by every device and the deployment. */
  async seed(slug: string, rows: number, title: string): Promise<void> {
    for (const device of this.devices) await this.open(device, true);
    const slugs = Array.from({ length: rows }, (_, row) => `${slug}-${row}`);
    for (const each of slugs)
      await this.client(0).mutation(api.documents.write, { slug: each, title, updatedAt: 0 });
    for (const [row, each] of slugs.entries()) {
      this.hostedIds[row] = await this.found(this.hosted, each, "the deployment");
      for (const device of this.devices) {
        const client = this.client(device);
        this.stops.push(client.watch(api.documents.read, { slug: each }).onUpdate(() => undefined));
        const id = await this.found(client, each, `device ${device}`);
        this.ids[device]?.push(id);
        this.stops.push(client.watch(api.documents.read, { id }).onUpdate(() => undefined));
        this.stops.push(
          client.watch(list, { where: { id }, paginationOpts: page }).onUpdate(() => undefined),
        );
      }
    }
  }

  async found(
    client: ConvexEmbeddedClient | ConvexHttpClient,
    slug: string,
    where: string,
  ): Promise<Id<"documents">> {
    const id = await waitUntil(
      async () =>
        (client instanceof ConvexHttpClient
          ? await client.query(api.documents.read, { slug })
          : await client.query(api.documents.read, { slug }))[0]?._id,
      (found) => found !== undefined,
      `${slug} on ${where}`,
      SETTLE,
    );
    if (id === undefined) throw new Error(`${slug} never reached ${where}`);
    return id;
  }

  async read(device: number | "hosted", row: number): Promise<Summary | undefined> {
    if (device === "hosted")
      return (await this.hosted.query(api.documents.read, { id: this.hostedIds[row] }))[0];
    return (await this.client(device).query(api.documents.read, { id: this.id(device, row) }))[0];
  }

  async revisions(device: number | "hosted", row: number) {
    const where = { id: device === "hosted" ? (this.hostedIds[row] ?? "") : this.id(device, row) };
    const args = { where, paginationOpts: page };
    return (
      device === "hosted"
        ? await this.hosted.query(list, args)
        : await this.client(device).query(list, args)
    ).page;
  }

  /** Waits until the deployment and every device hold `row` as `holds` says, and returns it. */
  async converged(
    row: number,
    holds: (found: Summary | undefined) => boolean,
    what: string,
  ): Promise<Summary | undefined> {
    let held: Summary | undefined;
    for (const device of ["hosted", ...this.devices] as const)
      held = await waitUntil(
        () => this.read(device, row),
        holds,
        `${what} on ${String(device)}`,
        SETTLE,
      ).catch(async (error: unknown) => {
        throw new Error(`${String(error)} ${await this.describe(row)}`);
      });
    return held;
  }

  /** Each replica's copy of `row` and the refused revisions it lists, for a failure message. */
  async describe(row: number): Promise<string> {
    const replicas = await Promise.all(
      (["hosted", ...this.devices] as const).map(async (device) => {
        if (device !== "hosted" && this.clients[device] === undefined) return `${device}: closed`;
        const found = await this.read(device, row);
        const refused = (await this.revisions(device, row)).filter(
          (revision) => revision.origin !== "savepoint",
        );
        const settled = device === "hosted" ? [] : (this.settled[device] ?? []);
        return `${String(device)}: ${JSON.stringify([found?.slug, found?.title, refused, settled])}`;
      }),
    );
    return replicas.join("; ");
  }

  async close(): Promise<void> {
    for (const stop of this.stops) {
      try {
        stop();
      } catch {
        // A watch of a client already closed has nothing left to stop.
      }
    }
    for (const client of this.clients) await client?.close();
    for (const id of this.hostedIds)
      await this.hosted.mutation(api.documents.del, { id }).catch(() => undefined);
    await Promise.all(
      this.directories.map((directory) => rm(directory, { recursive: true, force: true })),
    );
  }
}

/**
 * Authorization over a long offline branch (AGENTS.md, "Settlement and durability"): device 0
 * goes offline and runs a drawn branch of `replay:guarded` renames and title inserts over several
 * rows, while device 1 locks a drawn subset of those rows on the deployment and devices 1 and 2
 * insert into the locked rows' titles. When device 0 reconnects, the deployment's re-run of each
 * write is the truth: exactly the writes to a locked row are refused, each kept as a `rejected`
 * revision on device 0 alone, while every other write of the branch lands and the deployment and
 * every device converge on each row.
 */
test("a long offline branch the handler refuses partway rejects exactly those writes and converges", async () => {
  await hegel.testAsync(async (tc) => {
    const rows = tc.draw(gs.integers({ minValue: 2, maxValue: 3 }));
    const locks = Array.from({ length: rows }, () => tc.draw(gs.booleans()));
    // Partway: at least one row is locked and at least one is not.
    locks[0] = true;
    locks[rows - 1] = false;
    const branch = tc.draw(
      gs.arrays(
        gs.tuples(
          gs.integers({ minValue: 0, maxValue: rows - 1 }),
          gs.text({ alphabet: "abc", maxSize: 2 }),
        ),
        { minSize: 8, maxSize: 24 },
      ),
    );
    // Every row is written at least once, so the branch is refused partway.
    for (let row = 0; row < rows; row += 1) branch.push([row, "z"]);
    const concurrent = tc.draw(
      gs.arrays(
        gs.tuples(
          gs.integers({ minValue: 1, maxValue: 2 }),
          gs.sampledFrom(locks.flatMap((locked, row) => (locked ? [row] : []))),
          gs.text({ alphabet: "xy", minSize: 1, maxSize: 2 }),
        ),
        { maxSize: 6 },
      ),
    );
    const slug = `divergence-${crypto.randomUUID()}`;
    const fleet = new Fleet(3);
    try {
      await fleet.seed(slug, rows, "t");
      await fleet.open(0, false);

      const last = new Map<number, string>();
      for (const [index, [row, text]] of branch.entries()) {
        const renamed = `${slug}-${row}-a${index}`;
        await fleet
          .client(0)
          .mutation(api.replay.guarded, { id: fleet.id(0, row), slug: renamed, text });
        last.set(row, renamed);
      }
      for (const [row, locked] of locks.entries())
        if (locked)
          await fleet
            .client(1)
            .mutation(api.documents.write, { id: fleet.id(1, row), slug: `locked-${slug}-${row}` });
      // Every online device holds the locks before it writes the titles: a device's own title
      // write racing another's plain write is the plain-field law's, not this one's.
      for (const [row, locked] of locks.entries())
        if (locked)
          for (const device of ["hosted", 1, 2] as const)
            await waitUntil(
              () => fleet.read(device, row),
              (found) => found?.slug === `locked-${slug}-${row}`,
              `row ${row} locked on ${String(device)}`,
              SETTLE,
            );
      for (const [device, row, insert] of concurrent)
        await fleet.client(device).mutation(api.documents.retitle, {
          id: fleet.id(device, row),
          index: 0,
          delete: 0,
          insert,
        });

      await fleet.open(0, true);
      for (const [row, locked] of locks.entries()) {
        const slugged = locked ? `locked-${slug}-${row}` : last.get(row);
        await fleet.converged(row, (found) => found?.slug === slugged, `row ${row}'s slug`);
      }
      // The branch and the concurrent writers insert disjoint letters at the start of the title,
      // so each one's letters read in the title as its inserts, newest first.
      const letters = (title: string | undefined, alphabet: RegExp) =>
        Array.from(title ?? "")
          .filter((scalar) => alphabet.test(scalar))
          .join("");
      for (const [row, locked] of locks.entries()) {
        const own = locked
          ? ""
          : branch
              .filter(([written]) => written === row)
              .map(([, text]) => text)
              .reverse()
              .join("");
        const theirs = concurrent
          .filter(([, written]) => written === row)
          .reduce((length, [, , insert]) => length + insert.length, 0);
        await fleet.converged(
          row,
          (found) =>
            letters(found?.title, /[abcz]/) === own &&
            letters(found?.title, /[xy]/).length === theirs,
          `row ${row}'s title`,
        );
        const title = (await fleet.read("hosted", row))?.title;
        for (const device of fleet.devices)
          expect((await fleet.read(device, row))?.title, `row ${row} on device ${device}`).toBe(
            title,
          );
      }

      // The deployment's re-run of a write to a locked row throws, so it settles
      // `EMBEDDED_REJECTED`; a title insert whose group stands on a refused one of its own branch
      // is refused at admission first (`contextMismatch`), since that group is never placed.
      const expected: Array<Record<string, unknown>> = [];
      const refusedTitle = new Set<number>();
      for (const [row, text] of branch) {
        if (!locks[row]) expected.push({ outcome: "applied" });
        else if (text !== "" && refusedTitle.has(row))
          expected.push({
            outcome: "rejected",
            code: "EMBEDDED_INADMISSIBLE",
            refusal: "contextMismatch",
          });
        else expected.push({ outcome: "rejected", code: "EMBEDDED_REJECTED" });
        if (locks[row] && text !== "") refusedTitle.add(row);
      }
      const settled = await waitUntil(
        async () =>
          fleet.settled[0]?.filter((settled) => settled["function"] === "replay:guarded") ?? [],
        (found) => found.length === branch.length,
        "device 0's settlements",
        SETTLE,
      );
      expect(
        settled.map(({ outcome, code, refusal }) => ({
          outcome,
          ...(code === undefined ? {} : { code }),
          ...(refusal === undefined ? {} : { refusal }),
        })),
      ).toEqual(expected);

      for (const [row, locked] of locks.entries()) {
        const writes = branch.filter(([written]) => written === row).length;
        const refused = await waitUntil(
          async () =>
            (await fleet.revisions(0, row)).filter((revision) => revision.origin === "rejected"),
          (found) => found.length >= (locked ? writes : 0),
          `row ${row}'s rejected revisions on device 0`,
          SETTLE,
        );
        expect(refused.length, `rejected revisions of row ${row}`).toBe(locked ? writes : 0);
        for (const device of ["hosted", 1, 2] as const) {
          const held = (await fleet.revisions(device, row)).filter(
            (revision) => revision.origin === "rejected",
          );
          expect(held, `rejected revisions of row ${row} on ${String(device)}`).toEqual([]);
        }
      }
    } finally {
      await fleet.close();
    }
  }, settings(6));
}, 1_200_000);

/** The title after each `[index, delete, insert]` splice in turn. */
function spliced(title: string, splices: readonly Splice[]): string {
  let scalars = Array.from(title);
  for (const [index, remove, insert] of splices)
    scalars = [...scalars.slice(0, index), ...Array.from(insert), ...scalars.slice(index + remove)];
  return scalars.join("");
}

/**
 * The Epoch and Restore laws over a real deployment: device 0 saves the row (`rev:create`), then
 * goes offline, edits its title, restores the savepoint there (a new epoch of the title on the
 * device) and edits it again. Device 1 edits the title online meanwhile, and device 2 edits it
 * offline at the old epoch. Device 0 reconnects: its replay restores the savepoint on the
 * deployment, a new epoch there too, and its later edits stand on it, so the deployment, device 0
 * and device 1 converge on the savepoint with device 0's later edits. Device 2 reconnects behind
 * that epoch: each of its old-epoch edits is refused `foreignEpoch` and kept as its own `rejected`
 * revision on device 2 alone, and device 2 installs the new epoch and converges with the rest.
 */
test("a field restored offline reconnects into one epoch on the deployment and every device", async () => {
  await hegel.testAsync(async (tc) => {
    const edit = gs.composite((tc) => {
      const index = tc.draw(gs.integers({ minValue: 0, maxValue: 4 }));
      return [index, 0, tc.draw(gs.text({ alphabet: "ab", minSize: 1, maxSize: 2 }))] as const;
    });
    await restored({
      before: tc.draw(gs.arrays(edit, { minSize: 1, maxSize: 4 })),
      after: tc.draw(gs.arrays(edit, { maxSize: 4 })),
      online: tc.draw(
        gs.arrays(gs.text({ alphabet: "xy", minSize: 1, maxSize: 2 }), { maxSize: 3 }),
      ),
      behind: tc.draw(
        gs.arrays(gs.text({ alphabet: "pq", minSize: 1, maxSize: 2 }), { maxSize: 3 }),
      ),
    });
  }, settings(4));
}, 1_200_000);

type Splice = readonly [number, number, string];

async function restored({
  before,
  after,
  online,
  behind,
}: {
  before: readonly Splice[];
  after: readonly Splice[];
  online: readonly string[];
  behind: readonly string[];
}): Promise<void> {
  const saved = "seed";
  const slug = `epoch-${crypto.randomUUID()}`;
  const fleet = new Fleet(3);
  try {
    await fleet.seed(slug, 1, saved);
    const revision = await fleet.client(0).mutation(api.rev.create, { id: fleet.id(0, 0) });
    await waitUntil(
      () =>
        fleet.hosted.query(api.rev.get, { id: fleet.hostedIds[0] ?? "", revId: revision.revId }),
      (held) => held !== null,
      "the savepoint on the deployment",
      SETTLE,
    );
    await fleet.open(0, false);
    await fleet.open(2, false);

    let title = saved;
    for (const [index, remove, insert] of before) {
      const at = Math.min(index, Array.from(title).length);
      await fleet.client(0).mutation(api.documents.retitle, {
        id: fleet.id(0, 0),
        index: at,
        delete: remove,
        insert,
      });
      title = spliced(title, [[at, remove, insert]]);
    }
    await fleet.client(0).mutation(api.rev.restore, { id: fleet.id(0, 0), revId: revision.revId });
    expect((await fleet.read(0, 0))?.title).toBe(saved);
    title = saved;
    for (const [index, remove, insert] of after) {
      const at = Math.min(index, Array.from(title).length);
      await fleet.client(0).mutation(api.documents.retitle, {
        id: fleet.id(0, 0),
        index: at,
        delete: remove,
        insert,
      });
      title = spliced(title, [[at, remove, insert]]);
    }
    for (const insert of online)
      await fleet
        .client(1)
        .mutation(api.documents.retitle, { id: fleet.id(1, 0), index: 0, delete: 0, insert });
    for (const insert of behind)
      await fleet
        .client(2)
        .mutation(api.documents.retitle, { id: fleet.id(2, 0), index: 0, delete: 0, insert });
    await waitUntil(
      () => fleet.read("hosted", 0),
      (found) => online.every((insert) => found?.title.includes(insert) === true),
      "device 1's edits on the deployment",
      SETTLE,
    );

    await fleet.open(0, true);
    const restored = title;
    for (const device of ["hosted", 0, 1] as const)
      await waitUntil(
        () => fleet.read(device, 0),
        (found) => found?.title === restored,
        `the restored title with device 0's later edits on ${String(device)}`,
        SETTLE,
      );

    await fleet.open(2, true);
    await fleet.converged(0, (found) => found?.title === restored, "the restored title");
    const refused = await waitUntil(
      async () =>
        fleet.settled[2]?.filter((settled) => settled["function"] === "documents:retitle"),
      (found) => found?.length === behind.length,
      "device 2's settlements",
      SETTLE,
    );
    expect(refused?.map(({ outcome, code, refusal }) => ({ outcome, code, refusal }))).toEqual(
      behind.map(() => ({
        outcome: "rejected",
        code: "EMBEDDED_INADMISSIBLE",
        refusal: "foreignEpoch",
      })),
    );
    // Each refused edit is kept on its device as the row it wrote, and nowhere else.
    const images = behind.map(
      (_, edit) =>
        behind
          .slice(0, edit + 1)
          .reverse()
          .join("") + saved,
    );
    const kept = await waitUntil(
      async () =>
        (await fleet.revisions(2, 0)).filter((revision) => revision.origin === "rejected"),
      (found) => found.length >= behind.length,
      "device 2's rejected revisions",
      SETTLE,
    ).catch(async (error: unknown) => {
      throw new Error(`${String(error)} ${await fleet.describe(0)}`);
    });
    expect(
      new Set(kept.map((revision) => Reflect.get(Object(Reflect.get(revision, "value")), "title"))),
    ).toEqual(new Set(images));
    expect(kept).toHaveLength(images.length);
    for (const device of ["hosted", 0, 1] as const)
      expect(
        (await fleet.revisions(device, 0)).filter((revision) => revision.origin === "rejected"),
        `rejected revisions on ${String(device)}`,
      ).toEqual([]);
  } finally {
    await fleet.close();
  }
}
