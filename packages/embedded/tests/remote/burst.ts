import { readFileSync } from "node:fs";
import { rm } from "node:fs/promises";
import { join } from "node:path";

import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";
import { expect, test } from "vitest";

import schema from "../../../../demos/app/convex/schema";
import { api } from "../fixture/convex/_generated/api";
import type { Id } from "../fixture/convex/_generated/dataModel";
import * as documents from "../fixture/convex/documents";
import * as meta from "../fixture/convex/meta";
import { settings } from "../testkit/merge/history";
import { fixtureRemoteUrl } from "../testkit/remote";
import { waitUntil } from "../testkit/runtime";
import { Scratch } from "../testkit/scratch";

const remoteUrl = fixtureRemoteUrl();

/**
 * Eight devices, and a drawn two to seven, writing one field at once never lose a push to contention: each adds its
 * own members to one document's tags, every push lands (Convex retries a push that loses an OCC
 * race; none runs out of retries), and every replica holds every member. Pushes to one field
 * serialize on the slot rows they write and on its `tails` row; with the backend's log named in
 * `EMBEDDED_BACKEND_LOG` the law prints how many retries the burst cost.
 */
test("concurrent writers of one field never lose a push to contention", async () => {
  const log = process.env["EMBEDDED_BACKEND_LOG"] ?? "";
  const retries = () =>
    log === "" ? 0 : (readFileSync(log, "utf8").match(/retrying Udf/g) ?? []).length;
  const lines: string[] = [];
  await hegel.testAsync(async (tc) => {
    // Eight writers every case, as the law is stated, and a drawn count beside them.
    for (const writers of [8, tc.draw(gs.integers({ minValue: 2, maxValue: 7 }))]) {
      const directories = Array.from({ length: writers }, (_, at) =>
        Scratch.directory(`embedded-burst-${at}-`),
      );
      const clients = directories.map(
        (directory) =>
          new ConvexEmbeddedClient({
            modules: { documents, meta },
            path: join(directory, "embedded.sqlite3"),
            schema,
            url: remoteUrl,
          }),
      );
      try {
        for (const client of clients) await client.open();
        const slug = `burst-${crypto.randomUUID()}`;
        const stops: (() => void)[] = [];
        await clients[0]?.mutation(api.documents.write, { slug, title: "t" });
        for (const client of clients)
          stops.push(client.watch(api.documents.read, { slug }).onUpdate(() => undefined));
        const watched = new Set<ConvexEmbeddedClient>();
        const ids = await Promise.all(
          clients.map((client) =>
            waitUntil(
              async () => {
                const [row] = await client.query(api.documents.read, { slug });
                if (row === undefined) return undefined;
                if (!watched.has(client)) {
                  watched.add(client);
                  stops.push(client.watch(api.meta.get, { id: row._id }).onUpdate(() => undefined));
                }
                return (await client.query(api.meta.get, { id: row._id })) === null
                  ? undefined
                  : row._id;
              },
              (id) => id !== undefined,
              "the document and its meta",
              30_000,
            ),
          ),
        );
        const before = retries();
        let failed = 0;
        await Promise.all(
          clients.map(async (client, at) => {
            for (let edit = 0; edit < 12; edit += 1)
              await client
                .mutation(api.meta.updateTags, {
                  id: ids[at] as Id<"documents">,
                  tag: `w${at}e${edit}`,
                  present: true,
                })
                .catch(() => {
                  failed += 1;
                });
          }),
        );
        await waitUntil(
          async () => {
            const held = await Promise.all(
              clients.map(
                async (client, at) =>
                  (await client.query(api.meta.get, { id: ids[at] as Id<"documents"> }))?.tags
                    .length,
              ),
            );
            return held.every((count) => count === writers * 12);
          },
          (done) => done,
          "every replica holding every tag",
          90_000,
        );
        expect(failed).toBe(0);
        lines.push(JSON.stringify({ writers, pushes: writers * 12, retries: retries() - before }));
        for (const stop of stops) stop();
      } finally {
        for (const client of clients) await client.close();
        await Promise.all(
          directories.map((directory) => rm(directory, { recursive: true, force: true })),
        );
      }
    }
  }, settings(3));
  console.log(lines.join("\n"));
}, 900_000);
