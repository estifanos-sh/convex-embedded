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
import { read as readTime } from "../testkit/time";

const remoteUrl = fixtureRemoteUrl();
const list = makeFunctionReference<
  "query",
  { where: { id: string }; paginationOpts: { cursor: string | null; numItems: number } },
  { page: Array<{ revId: string; origin: string; status: string }> }
>("rev:list");
const restore = makeFunctionReference<
  "mutation",
  { id: string; revId: string },
  { revId: string; origin: string; status: string }
>("rev:restore");

async function openClient(directory: string, online = true): Promise<ConvexEmbeddedClient> {
  const client = new ConvexEmbeddedClient({
    modules: { documents, replay, rev },
    path: join(directory, "embedded.sqlite3"),
    schema,
    ...(online ? { url: remoteUrl } : {}),
  });
  await client.open();
  return client;
}

/**
 * An offline title edit whose authorization read moved: the device splices the title it holds
 * while another device retitles it, and the deployment's run of the same handler, reading the
 * title that moved, no longer authors the group the device carried. The push settles as the
 * conflict it is: the authoritative title stands and the device keeps its edit as a revision.
 */
test("an offline edit whose read moved settles as a conflict and keeps a revision", async () => {
  const hosted = new ConvexHttpClient(remoteUrl);
  const slug = `conflict-${crypto.randomUUID()}`;
  const [leftDirectory, rightDirectory] = [
    Scratch.directory("embedded-conflict-left-"),
    Scratch.directory("embedded-conflict-right-"),
  ];
  const opened: ConvexEmbeddedClient[] = [];
  const watches: (() => void)[] = [];
  const open = async (directory: string, online = true) => {
    const client = await openClient(directory, online);
    opened.push(client);
    if (online)
      watches.push(client.watch(api.documents.read, { prefix: slug }).onUpdate(() => undefined));
    return client;
  };
  const row = async (client: ConvexEmbeddedClient, title?: string) => {
    const found = await waitUntil(
      () => client.query(api.documents.read, { slug }).then((rows) => rows[0]),
      (value) => value !== undefined && (title === undefined || value.title === title),
      `the document${title === undefined ? "" : ` titled ${title}`}`,
      20_000,
    );
    if (!found) throw new Error("Missing replicated document");
    return found;
  };
  const retitle = (client: ConvexEmbeddedClient, id: Id<"documents">, from: string, to: string) =>
    client.mutation(api.documents.write, {
      id,
      splices: [{ index: 0, delete: Array.from(from).length, insert: to }],
    });
  try {
    let left = await open(leftDirectory);
    const right = await open(rightDirectory);
    await left.mutation(api.documents.write, { slug, title: "local", updatedAt: readTime() });
    await Promise.all([row(left), row(right)]);
    await left.close();

    left = await open(leftDirectory, false);
    const offline = await row(left);
    await retitle(left, offline._id, offline.title, "offline");
    await left.close();

    const authoritative = await row(right, "local");
    await retitle(right, authoritative._id, authoritative.title, "authoritative");
    await waitUntil(
      async () => (await hosted.query(api.documents.read, { slug }))[0]?.title,
      (title) => title === "authoritative",
      "the authoritative title on the deployment",
      20_000,
    );

    left = await open(leftDirectory);
    const settled = await row(left, "authoritative");
    const revisions = await waitUntil(
      async () =>
        (
          await left.query(list, {
            where: { id: settled._id },
            paginationOpts: { cursor: null, numItems: 64 },
          })
        ).page.length,
      (count) => count > 0,
      "the offline edit kept as a revision",
      20_000,
    );
    expect(revisions).toBeGreaterThan(0);
    expect((await hosted.query(api.documents.read, { slug }))[0]?.title).toBe("authoritative");
  } finally {
    for (const stop of watches) stop();
    await Promise.all(opened.map((client) => client.close()));
    const seeded = (await hosted.query(api.documents.read, { slug }))[0];
    if (seeded) await hosted.mutation(api.documents.del, { id: seeded._id });
    await Promise.all(
      [leftDirectory, rightDirectory].map((directory) =>
        rm(directory, { recursive: true, force: true }),
      ),
    );
  }
}, 90_000);

/**
 * A refused write is recovered on every device: one device's offline rename and title insert is
 * refused on replay, as a conflict (another device renamed the row) or as a rejection (another
 * device locked it, and the handler refuses a locked row). The device lists the refusal, restores
 * it online or offline, and the deployment replays the restore, from its own copy of a conflict
 * and from the revision the push carries for a rejection it never held. Every device and the
 * deployment converge on the restored row, the device lists the revision `active`, and a conflict
 * is `active` on the other device too while a rejection never reaches it.
 */
test("a refused write listed, restored and replayed converges on every device", async () => {
  const hosted = new ConvexHttpClient(remoteUrl);
  await hegel.testAsync(async (tc) => {
    const origin = tc.draw(gs.sampledFrom(["conflict", "rejected"] as const));
    const text = tc.draw(gs.text({ alphabet: "abc", maxSize: 3 }));
    const suffix = tc.draw(gs.text({ alphabet: "xyz", minSize: 1, maxSize: 3 }));
    const offline = tc.draw(gs.booleans());
    const slug = `recover-${crypto.randomUUID()}`;
    const [leftDirectory, rightDirectory] = [
      Scratch.directory("embedded-recover-left-"),
      Scratch.directory("embedded-recover-right-"),
    ];
    const opened: ConvexEmbeddedClient[] = [];
    const watches: (() => void)[] = [];
    // Each device names the row by its own local id, and the deployment by its hosted one.
    const ids = new Map<string, Id<"documents">>();
    let hostedId: Id<"documents"> | undefined;
    const open = async (directory: string, online = true) => {
      const client = await openClient(directory, online);
      opened.push(client);
      if (online)
        watches.push(
          client
            .watch(
              api.documents.read,
              ids.has(directory) ? { id: ids.get(directory) } : { prefix: slug },
            )
            .onUpdate(() => undefined),
        );
      return client;
    };
    const close = async (client: ConvexEmbeddedClient) => {
      opened.splice(opened.indexOf(client), 1);
      await client.close();
    };
    const page = { cursor: null, numItems: 64 };
    try {
      let left = await open(leftDirectory);
      const right = await open(rightDirectory);
      const created = await left.mutation(api.documents.write, {
        slug,
        title: "t",
        updatedAt: readTime(),
      });
      const row = created._id;
      ids.set(leftDirectory, row);
      const shared = await waitUntil(
        async () => (await hosted.query(api.documents.read, { slug }))[0]?._id,
        (found) => found !== undefined,
        "the row on the deployment",
      );
      const theirs = await waitUntil(
        async () => (await right.query(api.documents.read, { slug }))[0]?._id,
        (found) => found !== undefined,
        "the row on the other device",
      );
      if (shared === undefined || theirs === undefined) throw new Error("the row never synced");
      hostedId = shared;
      ids.set(rightDirectory, theirs);
      watches.push(left.watch(api.documents.read, { id: row }).onUpdate(() => undefined));
      watches.push(right.watch(api.documents.read, { id: theirs }).onUpdate(() => undefined));
      const read = async (client: ConvexEmbeddedClient | ConvexHttpClient) =>
        (client instanceof ConvexHttpClient
          ? await client.query(api.documents.read, { id: shared })
          : await client.query(api.documents.read, { id: client === right ? theirs : row }))[0];
      await close(left);

      left = await open(leftDirectory, false);
      await left.mutation(api.replay.guarded, { id: row, slug: `a-${suffix}`, text });
      await close(left);
      await right.mutation(api.documents.write, {
        id: theirs,
        slug: origin === "rejected" ? `locked-${suffix}` : `b-${suffix}`,
      });
      await waitUntil(
        () => read(hosted),
        (row) => row?.slug !== slug,
        "the other device's rename on the deployment",
      );

      left = await open(leftDirectory);
      watches.push(
        left.watch(list, { where: { id: row }, paginationOpts: page }).onUpdate(() => {}),
      );
      const refused = await waitUntil(
        async () =>
          (await left.query(list, { where: { id: row }, paginationOpts: page })).page.find(
            (revision) => revision.origin === origin,
          ),
        (revision) => revision !== undefined,
        `the ${origin} revision on its device`,
      );
      if (refused === undefined) throw new Error("no refused revision");
      // The settlement re-roots the row on what the deployment holds; the restore follows it.
      const authoritative = (await read(hosted))?.slug;
      await waitUntil(
        () => read(left),
        (found) => found?.slug === authoritative,
        "the deployment's row on the refused device",
      );
      if (offline) {
        await close(left);
        left = await open(leftDirectory, false);
      }
      const restored = await left.mutation(restore, { id: row, revId: refused.revId });
      expect(restored).toMatchObject({ revId: refused.revId, origin, status: "active" });
      if (offline) {
        await close(left);
        left = await open(leftDirectory);
      }

      const expected = { slug: `a-${suffix}`, title: `${text}t` };
      for (const [name, client] of [
        ["deployment", hosted],
        ["restoring device", left],
        ["other device", right],
      ] as const) {
        const row = await waitUntil(
          () => read(client),
          (value) => value?.slug === expected.slug && value.title === expected.title,
          `the restored row on the ${name}`,
        );
        expect(row).toMatchObject(expected);
      }
      const listed = async (client: ConvexEmbeddedClient) =>
        (
          await client.query(list, {
            where: { id: client === right ? theirs : row },
            paginationOpts: page,
          })
        ).page.find((revision) => revision.revId === refused.revId);
      expect(await listed(left)).toMatchObject({ status: "active" });
      watches.push(
        right.watch(list, { where: { id: theirs }, paginationOpts: page }).onUpdate(() => {}),
      );
      if (origin === "conflict") {
        await waitUntil(
          () => listed(right),
          (revision) => revision?.status === "active",
          "the restored conflict active on the other device",
        );
      } else {
        expect(await listed(right)).toBeUndefined();
      }
    } finally {
      for (const stop of watches) stop();
      await Promise.all(opened.map((client) => client.close()));
      if (hostedId !== undefined)
        await hosted.mutation(api.documents.del, { id: hostedId }).catch(() => undefined);
      await Promise.all(
        [leftDirectory, rightDirectory].map((directory) =>
          rm(directory, { recursive: true, force: true }),
        ),
      );
    }
  }, settings(6));
}, 600_000);
