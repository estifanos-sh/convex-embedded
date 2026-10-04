import { rm } from "node:fs/promises";
import { join } from "node:path";

import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexHttpClient } from "convex/browser";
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
import { read as readTime } from "../testkit/time";

const remoteUrl = fixtureRemoteUrl();

type Summary = { _id: Id<"documents">; slug: string; title: string; updatedAt: number };

/** Two devices and the deployment, each naming the shared row by its own id. */
class Pair {
  readonly hosted = new ConvexHttpClient(remoteUrl);
  readonly directories = [
    Scratch.directory("embedded-plain-a-"),
    Scratch.directory("embedded-plain-b-"),
  ];
  readonly clients: Array<ConvexEmbeddedClient | undefined> = [undefined, undefined];
  readonly ids: Array<Id<"documents"> | undefined> = [undefined, undefined];
  readonly stops: Array<() => void> = [];
  hostedId: Id<"documents"> | undefined;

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
    const id = this.ids[device];
    if (online && id !== undefined)
      this.stops.push(client.watch(api.documents.read, { id }).onUpdate(() => undefined));
    return client;
  }

  /** A row device 0 creates under `slug`, held by both devices and the deployment. */
  async seed(slug: string): Promise<void> {
    const [left, right] = [await this.open(0, true), await this.open(1, true)];
    const created = await left.mutation(api.documents.write, {
      slug,
      title: "t",
      updatedAt: 0,
    });
    this.ids[0] = created._id;
    this.stops.push(left.watch(api.documents.read, { id: created._id }).onUpdate(() => undefined));
    this.stops.push(right.watch(api.documents.read, { slug }).onUpdate(() => undefined));
    this.hostedId = await waitUntil(
      async () => (await this.hosted.query(api.documents.read, { slug }))[0]?._id,
      (found) => found !== undefined,
      "the row on the deployment",
    );
    this.ids[1] = await waitUntil(
      async () => (await right.query(api.documents.read, { slug }))[0]?._id,
      (found) => found !== undefined,
      "the row on the other device",
    );
  }

  async read(device: number | "hosted"): Promise<Summary | undefined> {
    if (device === "hosted")
      return (await this.hosted.query(api.documents.read, { id: this.hostedId }))[0];
    const client = this.clients[device];
    if (client === undefined) throw new Error(`device ${device} is closed`);
    return (await client.query(api.documents.read, { id: this.ids[device] }))[0];
  }

  /** Waits until the deployment and both devices hold the row as `holds` says. */
  async converged(holds: (row: Summary | undefined) => boolean, what: string): Promise<void> {
    for (const device of ["hosted", 0, 1] as const)
      await waitUntil(() => this.read(device), holds, `${what} on ${String(device)}`);
  }

  async close(): Promise<void> {
    for (const stop of this.stops) {
      try {
        stop();
      } catch {
        // A watch of a client already closed has nothing left to stop.
      }
    }
    await Promise.all(this.clients.map((client) => client?.close()));
    if (this.hostedId !== undefined)
      await this.hosted.mutation(api.documents.del, { id: this.hostedId }).catch(() => undefined);
    await Promise.all(
      this.directories.map((directory) => rm(directory, { recursive: true, force: true })),
    );
  }
}

/**
 * Plain fields are plain Convex (AGENTS.md, "Settlement and durability"): two devices write the
 * same plain field offline and sync in a drawn order, and the later sync wins on the deployment and
 * on both devices; a write that reads and decides (an increment) counts on the deployment's row, so
 * two offline increments both land.
 */
test("two offline devices: the later sync wins, and an increment counts on the deployment's row", async () => {
  await hegel.testAsync(async (tc) => {
    const increment = tc.draw(gs.booleans());
    const later = tc.draw(gs.integers({ minValue: 0, maxValue: 1 }));
    const pair = new Pair();
    try {
      await pair.seed(`plain-${crypto.randomUUID()}`);
      for (const device of [0, 1]) {
        const client = await pair.open(device, false);
        const id = pair.ids[device];
        if (id === undefined) throw new Error("the row is held");
        if (increment) await client.mutation(api.replay.bump, { id });
        else await client.mutation(api.documents.write, { id, updatedAt: 100 + device });
      }
      const first = 1 - later;
      await pair.open(first, true);
      await waitUntil(
        () => pair.read("hosted"),
        (row) => row?.updatedAt === (increment ? 1 : 100 + first),
        "the first sync on the deployment",
      );
      await pair.open(later, true);
      const expected = increment ? 2 : 100 + later;
      await pair.converged((row) => row?.updatedAt === expected, `updatedAt ${expected}`);
    } finally {
      await pair.close();
    }
  }, settings(4));
}, 600_000);

/**
 * A replay reads what the deployment holds, not what its device held: a device that holds one row
 * of a slug range stamps the range offline, and its replay stamps every row the deployment holds in
 * the range, rows the device never held among them.
 */
test("a write over a range the device never fully held applies to the deployment's whole range", async () => {
  await hegel.testAsync(async (tc) => {
    const others = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
    const prefix = `unheld-${crypto.randomUUID()}`;
    const pair = new Pair();
    const created: Id<"documents">[] = [];
    try {
      await pair.seed(`${prefix}-0`);
      const writer = pair.clients[1];
      if (writer === undefined) throw new Error("the other device is open");
      for (let other = 1; other <= others; other += 1) {
        await writer.mutation(api.documents.write, {
          slug: `${prefix}-${other}`,
          title: "t",
          updatedAt: 0,
        });
      }
      const range = await waitUntil(
        () => pair.hosted.query(api.documents.read, { prefix }),
        (rows) => rows.length === others + 1,
        "the other device's rows on the deployment",
      );
      created.push(...range.filter((row) => row._id !== pair.hostedId).map((row) => row._id));
      const device = await pair.open(0, false);
      const held = await device.query(api.documents.read, { prefix });
      expect(held.map((row) => row.slug)).toEqual([`${prefix}-0`]);
      const stamp = readTime();
      await device.mutation(api.replay.stamp, { prefix, updatedAt: stamp });
      await pair.open(0, true);
      await waitUntil(
        () => pair.hosted.query(api.documents.read, { prefix }),
        (rows) => rows.length === others + 1 && rows.every((row) => row.updatedAt === stamp),
        "every row of the range stamped on the deployment",
      );
      await pair.converged((row) => row?.updatedAt === stamp, "the device's own row");
    } finally {
      for (const id of created)
        await pair.hosted.mutation(api.documents.del, { id }).catch(() => undefined);
      await pair.close();
    }
  }, settings(3));
}, 600_000);

/**
 * A plain write reaches every device, whatever that device wrote to the row before: device 1
 * inserts into the row's collaborative title, and once the deployment holds it, device 0 renames
 * the row. The rename reaches the deployment and both devices beside the merged title.
 */
test("a rename reaches a device that edited the row's title before it", async () => {
  await hegel.testAsync(async (tc) => {
    const suffix = tc.draw(gs.text({ alphabet: "xyz", minSize: 1, maxSize: 3 }));
    const insert = tc.draw(gs.text({ alphabet: "ab", minSize: 1, maxSize: 2 }));
    const slug = `plain-${crypto.randomUUID()}`;
    const pair = new Pair();
    try {
      await pair.seed(slug);
      const [renamer, editor] = [pair.clients[0], pair.clients[1]];
      const [renamed, edited] = [pair.ids[0], pair.ids[1]];
      if (!renamer || !editor || !renamed || !edited) throw new Error("both devices hold the row");
      // The editor follows the row by its id: the rename moves it out of the page its slug names,
      // and a device keeps a row only while a page it holds returns it.
      pair.stops.push(editor.watch(api.documents.read, { id: edited }).onUpdate(() => undefined));
      await editor.mutation(api.documents.retitle, { id: edited, index: 0, delete: 0, insert });
      await pair.converged((row) => row?.title === `${insert}t`, "the title edit");
      await renamer.mutation(api.documents.write, { id: renamed, slug: `${slug}-${suffix}` });
      await pair.converged((row) => row?.slug === `${slug}-${suffix}`, "the rename");
    } finally {
      await pair.close();
    }
  }, settings(3));
}, 600_000);
