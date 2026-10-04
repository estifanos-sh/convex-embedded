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
import * as rev from "../fixture/convex/rev";
import type { Id } from "../fixture/convex/_generated/dataModel";
import { settings } from "../testkit/merge/history";
import { fixtureRemoteUrl } from "../testkit/remote";
import { waitUntil } from "../testkit/runtime";
import { Scratch } from "../testkit/scratch";
import { read as readTime } from "../testkit/time";

const remoteUrl = fixtureRemoteUrl();
const create = makeFunctionReference<"mutation", { id: string }, { revId: string }>("rev:create");
const restore = makeFunctionReference<
  "mutation",
  { id: string; revId: string },
  { revId: string; origin: string; status: string }
>("rev:restore");

async function openClient(directory: string, online = true): Promise<ConvexEmbeddedClient> {
  const client = new ConvexEmbeddedClient({
    modules: { documents, rev },
    path: join(directory, "embedded.sqlite3"),
    schema,
    ...(online ? { url: remoteUrl } : {}),
  });
  await client.open();
  return client;
}

/**
 * A savepoint restore is an ordinary write: one device saves a title, prefixes it, and later
 * restores the savepoint offline while another device appends to the title online. The restore
 * diffs the saved title against the title as the restoring device holds it, retracting the prefix,
 * and merges with the concurrent append: every device and the deployment converge on the saved
 * title with the append, and nothing either device wrote is dropped by an epoch change.
 */
test("a savepoint restore converges with concurrent edits on every device", async () => {
  const hosted = new ConvexHttpClient(remoteUrl);
  await hegel.testAsync(async (tc) => {
    const saved = tc.draw(gs.text({ alphabet: "abc", maxSize: 4 }));
    const prefix = tc.draw(gs.text({ alphabet: "mn", minSize: 1, maxSize: 3 }));
    const suffix = tc.draw(gs.text({ alphabet: "xyz", minSize: 1, maxSize: 3 }));
    const appendFirst = tc.draw(gs.booleans());
    const slug = `savepoint-${crypto.randomUUID()}`;
    const [leftDirectory, rightDirectory] = [
      Scratch.directory("embedded-savepoint-left-"),
      Scratch.directory("embedded-savepoint-right-"),
    ];
    const opened: ConvexEmbeddedClient[] = [];
    const watches: (() => void)[] = [];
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
    try {
      let left = await open(leftDirectory);
      const right = await open(rightDirectory);
      const created = await left.mutation(api.documents.write, {
        slug,
        title: saved,
        updatedAt: readTime(),
      });
      const row = created._id;
      ids.set(leftDirectory, row);
      const savepoint = await left.mutation(create, { id: row });
      await left.mutation(api.documents.editTitle, {
        id: row,
        base: saved,
        next: `${prefix}${saved}`,
      });
      const shared = await waitUntil(
        async () => (await hosted.query(api.documents.read, { slug }))[0],
        (found) => found?.title === `${prefix}${saved}`,
        "the prefixed title on the deployment",
      );
      const theirs = await waitUntil(
        async () => (await right.query(api.documents.read, { slug }))[0],
        (found) => found?.title === `${prefix}${saved}`,
        "the prefixed title on the other device",
      );
      if (shared === undefined || theirs === undefined) throw new Error("the row never synced");
      hostedId = shared._id;
      ids.set(rightDirectory, theirs._id);
      watches.push(right.watch(api.documents.read, { id: theirs._id }).onUpdate(() => undefined));
      await close(left);

      const append = async () =>
        await right.mutation(api.documents.editTitle, {
          id: theirs._id,
          base: `${prefix}${saved}`,
          next: `${prefix}${saved}${suffix}`,
        });
      if (appendFirst) await append();
      left = await open(leftDirectory, false);
      const restored = await left.mutation(restore, { id: row, revId: savepoint.revId });
      expect(restored).toMatchObject({ revId: savepoint.revId, status: "active" });
      expect((await left.query(api.documents.read, { id: row }))[0]?.title).toBe(saved);
      await close(left);
      if (!appendFirst) await append();
      left = await open(leftDirectory);

      const expected = `${saved}${suffix}`;
      const read = async (client: ConvexEmbeddedClient | ConvexHttpClient) =>
        (client instanceof ConvexHttpClient
          ? await client.query(api.documents.read, { id: shared._id })
          : await client.query(api.documents.read, {
              id: client === right ? theirs._id : row,
            }))[0];
      for (const [name, client] of [
        ["deployment", hosted],
        ["restoring device", left],
        ["other device", right],
      ] as const) {
        const found = await waitUntil(
          () => read(client),
          (value) => value?.title === expected,
          `the restored title with the concurrent append on the ${name}`,
        );
        expect(found?.title).toBe(expected);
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
