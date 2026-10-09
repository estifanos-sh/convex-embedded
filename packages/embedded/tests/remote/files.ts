import { createHash } from "node:crypto";
import { resolveObjectURL } from "node:buffer";
import { rm } from "node:fs/promises";
import { join } from "node:path";

import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexHttpClient } from "convex/browser";
import { expect, test } from "vitest";

import schema from "../../../../demos/app/convex/schema";
import { ConvexEmbeddedClient, UploadFetch } from "@estifanos-sh/convex-embedded/node";
import { api } from "../fixture/convex/_generated/api";
import type { Id } from "../fixture/convex/_generated/dataModel";
import * as documents from "../fixture/convex/documents";
import * as files from "../fixture/convex/files";
import { settings } from "../testkit/merge/history";
import { fixtureRemoteUrl } from "../testkit/remote";
import { waitUntil } from "../testkit/runtime";
import { Scratch } from "../testkit/scratch";
import { read as readTime } from "../testkit/time";

const remoteUrl = fixtureRemoteUrl();

async function openClient(directory: string, online: boolean): Promise<ConvexEmbeddedClient> {
  const client = new ConvexEmbeddedClient({
    modules: { documents, files },
    path: join(directory, "embedded.sqlite3"),
    schema,
    ...(online ? { url: remoteUrl } : {}),
  });
  await client.open();
  return client;
}

/** Convex's `_storage` digest of `bytes`: sha256, base64. */
function digest(bytes: Uint8Array): string {
  return createHash("sha256").update(bytes).digest("base64");
}

/** The bytes behind a URL `getUrl` answered: a device's object URL, or the deployment's. */
async function fetched(url: string): Promise<Uint8Array> {
  const blob = url.startsWith("blob:") ? resolveObjectURL(url) : await (await fetch(url)).blob();
  if (blob === undefined) throw new Error(`no blob behind ${url}`);
  return new Uint8Array(await blob.arrayBuffer());
}

/** One drawn file: its bytes, whether an attachment row names it, and whether it is deleted. */
interface Drawn {
  bytes: Uint8Array<ArrayBuffer>;
  attached: boolean;
  deleted: boolean;
  restart: boolean;
  id?: string;
}

/**
 * Law (Store, One id, Order, Delete, Integrity): files stored offline answer an id at once and read
 * back their exact bytes and Convex's metadata on the device, across restarts and interleaved
 * deletes; once the device reconnects, every file reaches the deployment byte for byte before any
 * replay that names it runs (however many are queued), the rows naming it carry its hosted id, a
 * file deleted offline — before or after its upload — is gone there too, and on the device the
 * local id and the hosted id read the same file.
 */
test("files stored offline reach the deployment byte for byte under one id", async () => {
  const hosted = new ConvexHttpClient(remoteUrl);
  await hegel.testAsync(async (tc) => {
    const drawn: Drawn[] = tc.draw(
      gs.arrays(
        gs.composite((tc) => {
          const size = tc.draw(
            gs.oneOf(
              gs.sampledFrom([0, 1, 1023, 1024, 65_537]),
              gs.integers({ minValue: 0, maxValue: 200_000 }),
            ),
          );
          const seed = tc.draw(gs.integers({ minValue: 0, maxValue: 255 }));
          return {
            bytes: Uint8Array.from({ length: size }, (_, at) => (at * 31 + seed) % 256),
            attached: tc.draw(gs.booleans()),
            deleted: tc.draw(gs.booleans()),
            restart: tc.draw(gs.booleans()),
          };
        }),
        { minSize: 1, maxSize: 7 },
      ),
    );
    const directory = Scratch.directory("embedded-files-");
    const slug = `files-${crypto.randomUUID()}`;
    let client = await openClient(directory, false);
    const read = async (storageId: string) =>
      await client.query(api.files.read, { storageId: storageId as Id<"_storage"> });
    try {
      const document = await client.mutation(api.documents.write, {
        slug,
        title: "t",
        updatedAt: readTime(),
      });
      for (const [at, file] of drawn.entries()) {
        const url = await client.mutation(api.files.generateUploadUrl, {});
        const blob = new Blob([file.bytes], { type: "application/octet-stream" });
        const response = await new UploadFetch(client).fetch(url, { method: "POST", body: blob });
        file.id = ((await response.json()) as { storageId: string }).storageId;
        if (file.attached) {
          await client.mutation(api.files.attach, {
            contentType: "application/octet-stream",
            documentId: document._id,
            name: String(at),
            size: file.bytes.length,
            storageId: file.id as Id<"_storage">,
            token: `${slug}-${at}`,
          });
        }
        const earlier = drawn[tc.draw(gs.integers({ minValue: 0, maxValue: at }))];
        if (earlier?.deleted === true && earlier.id !== undefined) {
          const answer = await read(earlier.id);
          if (answer.file !== null) {
            await client.mutation(api.files.remove, { storageId: earlier.id as Id<"_storage"> });
          }
        }
        if (file.restart) {
          await client.close();
          client = await openClient(directory, false);
        }
      }
      const removed = new Set<string>();
      for (const file of drawn) {
        const answer = await read(file.id ?? "");
        if (answer.file === null) {
          expect(file.deleted).toBe(true);
          expect(answer.url).toBeNull();
          removed.add(file.id ?? "");
          continue;
        }
        expect(answer.file).toMatchObject({
          _id: file.id,
          size: file.bytes.length,
          sha256: digest(file.bytes),
          contentType: "application/octet-stream",
        });
        expect(await fetched(answer.url ?? "")).toEqual(file.bytes);
      }

      await client.close();
      client = await openClient(directory, true);
      const stop = client.watch(api.documents.read, { slug }).onUpdate(() => {});
      try {
        const hostedDocument = await waitUntil(
          async () => (await hosted.query(api.documents.read, { slug }))[0]?._id,
          (id) => id !== undefined,
          "the document on the deployment",
        );
        const attached = drawn.filter((file) => file.attached);
        const listed: Array<{
          name: string;
          storageId: string;
          file: { sha256: string; size: number } | null;
          url: string | null;
        }> = await waitUntil(
          () => hosted.query(api.files.list, { documentId: hostedDocument ?? "" }),
          (rows: Array<{ name: string; file: unknown }>) =>
            rows.length === attached.length &&
            rows.every(
              (row) => (row.file === null) === removed.has(drawn[Number(row.name)]?.id ?? ""),
            ),
          "every attachment on the deployment",
          30_000,
        );
        for (const row of listed) {
          const file = drawn[Number(row.name)];
          if (file?.id === undefined) throw new Error(`no drawn file ${row.name}`);
          expect(row.storageId.startsWith("_storage|")).toBe(false);
          if (removed.has(file.id)) {
            expect(row).toMatchObject({ file: null, url: null });
            continue;
          }
          expect(row.file).toMatchObject({ size: file.bytes.length, sha256: digest(file.bytes) });
          expect(await fetched(row.url ?? "")).toEqual(file.bytes);
          const local = await read(file.id);
          const mapped = await read(row.storageId);
          expect(mapped.file).toEqual(local.file);
          expect(await fetched(mapped.url ?? "")).toEqual(file.bytes);
        }
      } finally {
        stop();
      }
    } finally {
      await client.close();
      await rm(directory, { recursive: true, force: true });
    }
  }, settings(5));
}, 900_000);
