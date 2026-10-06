import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference, type FunctionReturnType } from "convex/server";
import { rm } from "node:fs/promises";
import { join } from "node:path";
import { describe, expect, test } from "vitest";
import { Scratch } from "../testkit/scratch";

import { api } from "../../../../demos/app/convex/_generated/api";
import schema from "../../../../demos/app/convex/schema";
import { ConvexEmbeddedClient } from "../../src/node/client";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { getTimerTime } from "../../src/lib/time";
import { read as readTime } from "../testkit/time";
import { seedDocument } from "../testkit/seed";
import { fixtureAdminKey, fixtureRemoteUrl, openPage } from "../testkit/remote";
import { waitUntil } from "../testkit/runtime";
import * as documents from "../fixture/convex/documents";

const remoteUrl = fixtureRemoteUrl();
const readAuthorizedDocument = makeFunctionReference<"query", { id: string }, Document | null>(
  "auth:read",
);
const pageDocuments = makeFunctionReference<
  "query",
  {
    paginationOpts: { cursor: string | null; numItems: number };
    prefix: string;
  },
  DocumentPage
>("documents:page");
const BLOB_CHUNK_BYTES = 196_608;
const runtime = {
  schemaHash: "production-contract",
  moduleGraphHash: "production-contract",
  contractId: CURRENT_WIRE_CONTRACT_ID,
};

interface Document {
  _creationTime: number;
  _id: string;
  body: Record<string, unknown>;
  slug: string;
  title: string;
  updatedAt: number;
}

interface DocumentPage {
  continueCursor: string;
  isDone: boolean;
  page: Document[];
}

describe("production pull contract", () => {
  test("rejects a stale protocol before reading app data", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    await expect(
      openPage(client, {
        functionName: "documents:read",
        args: { limit: 1 },
        runtime: { ...runtime, contractId: "sha256:unknown-contract" as never },
      }),
    ).rejects.toThrow();
  });

  test("derives complete membership from the app-authorized prefix query", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const prefix = `production-pull-${crypto.randomUUID()}`;
    const document = await seedDocument({
      slug: prefix,
      title: prefix,
    });
    try {
      const page = await openPage(client, {
        functionName: "documents:read",
        args: { prefix },
        runtime,
      });
      expect(page.members).toEqual([{ table: "documents", rowId: document._id }]);
      expect(page.changes).toContainEqual(
        expect.objectContaining({ op: "put", rowId: document._id, table: "documents" }),
      );
    } finally {
      await client.mutation(api.documents.del, { id: document._id });
    }
  });

  test("preserves normal authorization through the retained app query", async () => {
    const anonymous = new ConvexHttpClient(remoteUrl);
    const authenticated = new ConvexHttpClient(remoteUrl);
    authenticated.setAdminAuth(fixtureAdminKey(), {
      issuer: "https://cut2.embedded.test",
      subject: `cut2-${crypto.randomUUID()}`,
    });
    const prefix = `production-auth-${crypto.randomUUID()}`;
    const document = await seedDocument({
      slug: prefix,
      title: prefix,
    });
    try {
      await expect(
        openPage(anonymous, {
          functionName: "auth:read",
          args: { id: document._id },
          runtime,
        }),
      ).rejects.toThrow();
      const page = await openPage(authenticated, {
        functionName: "auth:read",
        args: { id: document._id },
        runtime,
      });
      expect(page.members).toEqual([{ table: "documents", rowId: document._id }]);
      expect(await authenticated.query(readAuthorizedDocument, { id: document._id })).toMatchObject(
        { _id: document._id },
      );
    } finally {
      await anonymous.mutation(api.documents.del, { id: document._id });
    }
  });

  test("applies a hosted retained-query transition without a local pull", async () => {
    const hosted = new ConvexHttpClient(remoteUrl);
    const prefix = `production-transition-${crypto.randomUUID()}`;
    const document = await seedDocument({
      slug: prefix,
      title: prefix,
    });
    const directory = await Promise.resolve(Scratch.directory("embedded-production-transition-"));
    const embedded = new ConvexEmbeddedClient({
      modules: { documents },
      path: join(directory, "embedded.sqlite3"),
      schema,
      url: remoteUrl,
    });
    await embedded.open();
    let updates = 0;
    const stop = embedded.watch(api.documents.read, { prefix }).onUpdate(() => {
      updates += 1;
    });
    let unrelated: string | undefined;
    try {
      const deadline = getTimerTime() + 15_000;
      let local = (await embedded.query(api.documents.read, { slug: prefix }))[0];
      while (!local && getTimerTime() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 100));
        local = (await embedded.query(api.documents.read, { slug: prefix }))[0];
      }
      expect(local?.slug).toBe(prefix);

      const updatesBeforeUnrelatedWrite = await stableCount(() => updates);
      const unrelatedDocument = await seedDocument({
        slug: `unrelated-${crypto.randomUUID()}`,
        title: `unrelated-${crypto.randomUUID()}`,
      });
      unrelated = unrelatedDocument._id;
      // Convex answers a new subscription at a state past every earlier write, so once a watch
      // opened now has pulled the unrelated document, the first watch has had every transition
      // that write made.
      const stopUnrelated = embedded
        .watch(api.documents.read, { prefix: unrelatedDocument.slug })
        .onUpdate(() => undefined);
      let seen = await embedded.query(api.documents.read, { slug: unrelatedDocument.slug });
      while (seen.length === 0 && getTimerTime() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 100));
        seen = await embedded.query(api.documents.read, { slug: unrelatedDocument.slug });
      }
      stopUnrelated();
      expect(seen).toHaveLength(1);
      expect(updates).toBe(updatesBeforeUnrelatedWrite);

      const hostedUpdatedAt = readTime() + 1_000;
      await hosted.mutation(api.documents.write, {
        id: document._id,
        updatedAt: hostedUpdatedAt,
      });

      while (local?.updatedAt !== hostedUpdatedAt && getTimerTime() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 100));
        local = (await embedded.query(api.documents.read, { slug: prefix }))[0];
      }
      expect(local?.updatedAt).toBe(hostedUpdatedAt);
      expect(updates).toBeGreaterThan(updatesBeforeUnrelatedWrite);
    } finally {
      stop();
      await embedded.close();
      if (unrelated) await hosted.mutation(api.documents.del, { id: unrelated as never });
      await hosted.mutation(api.documents.del, { id: document._id });
      await rm(directory, { recursive: true, force: true });
    }
  }, 20_000);

  test("returns only the merge payload after the accepted durable head", async () => {
    const hosted = new ConvexHttpClient(remoteUrl);
    const prefix = `production-merge-${crypto.randomUUID()}`;
    const document = await seedDocument({
      slug: prefix,
      title: "abc",
    });
    const directory = await Promise.resolve(Scratch.directory("embedded-production-merge-"));
    const embedded = new ConvexEmbeddedClient({
      modules: { documents },
      path: join(directory, "embedded.sqlite3"),
      schema,
      url: remoteUrl,
    });
    await embedded.open();
    const stop = embedded.watch(api.documents.read, { prefix }).onUpdate(() => undefined);
    try {
      let deadline = getTimerTime() + 15_000;
      let local = (await embedded.query(api.documents.read, { slug: prefix }))[0];
      while (!local && getTimerTime() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 100));
        local = (await embedded.query(api.documents.read, { slug: prefix }))[0];
      }
      if (!local) throw new Error("Embedded client did not pull the production document.");

      await embedded.mutation(api.documents.write, {
        id: local._id,
        splices: [{ delete: 0, index: 1, insert: "X" }],
      });
      deadline = getTimerTime() + 15_000;
      let remote = (await hosted.query(api.documents.read, { id: document._id }))[0];
      while (remote?.title !== "aXbc" && getTimerTime() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 100));
        remote = (await hosted.query(api.documents.read, { id: document._id }))[0];
      }
      expect(remote?.title).toBe("aXbc");

      const first = await openPage(hosted, {
        functionName: "documents:read",
        args: { prefix },
        runtime,
      });
      const firstField = first.merge.find(
        (field) => field.field === "title" && field.rowId === document._id,
      );
      if (!firstField) throw new Error("Initial pull did not contain the merge field.");
      const cursors = (field: { recent?: { effects: Array<{ cursor: string }> } } | undefined) =>
        (field?.recent?.effects ?? []).map(({ cursor }) => cursor);
      // A field below its first fold travels as its recent effects rather than a checkpoint.
      expect(cursors(firstField).at(-1)).toBe(firstField.latestCursor);

      await embedded.mutation(api.documents.write, {
        id: local._id,
        splices: [{ delete: 0, index: 2, insert: "Y" }],
      });
      deadline = getTimerTime() + 15_000;
      remote = (await hosted.query(api.documents.read, { id: document._id }))[0];
      while (remote?.title !== "aXYbc" && getTimerTime() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 100));
        remote = (await hosted.query(api.documents.read, { id: document._id }))[0];
      }
      expect(remote?.title).toBe("aXYbc");

      const beforeRequest = await openPage(hosted, {
        functionName: "documents:read",
        args: { prefix },
        runtime,
      });
      const beforeRequestField = beforeRequest.merge.find(
        (field: any) => field.field === "title" && field.rowId === document._id,
      );
      expect(beforeRequestField?.checkpoint?.hash).toBe(firstField.checkpoint?.hash);
      expect(beforeRequestField?.latestCursor).not.toBe(firstField.latestCursor);
      expect(cursors(beforeRequestField)).toEqual([
        ...cursors(firstField),
        beforeRequestField?.latestCursor,
      ]);

      await embedded.mutation(api.documents.write, {
        id: local._id,
        splices: [{ delete: 0, index: 3, insert: "Z" }],
      });
      deadline = getTimerTime() + 15_000;
      remote = (await hosted.query(api.documents.read, { id: document._id }))[0];
      while (remote?.title !== "aXYZbc" && getTimerTime() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 100));
        remote = (await hosted.query(api.documents.read, { id: document._id }))[0];
      }
      expect(remote?.title).toBe("aXYZbc");

      const afterCheckpoint = await openPage(hosted, {
        functionName: "documents:read",
        args: { prefix },
        runtime,
      });
      const afterCheckpointField = afterCheckpoint.merge.find(
        (field: any) => field.field === "title" && field.rowId === document._id,
      );
      expect(afterCheckpointField?.latestCursor).not.toBe(beforeRequestField?.latestCursor);
      expect(cursors(afterCheckpointField)).toEqual([
        ...cursors(beforeRequestField),
        afterCheckpointField?.latestCursor,
      ]);
    } finally {
      stop();
      await embedded.close();
      await hosted.mutation(api.documents.del, { id: document._id });
      await rm(directory, { recursive: true, force: true });
    }
  }, 25_000);

  test("pulls a checkpoint larger than one Convex value into a fresh client", async () => {
    const hosted = new ConvexHttpClient(remoteUrl);
    const prefix = `production-large-${crypto.randomUUID()}`;
    // Three UTF-8 bytes per scalar: the checkpoint spans chunks while the text stays within what a
    // hosted query can materialize (a 350k-scalar text exhausts the 64 MB function heap).
    const text = "€".repeat(80_000);
    const document = await seedDocument({
      slug: prefix,
      title: text,
    });
    const directories = await Promise.all([
      Promise.resolve(Scratch.directory("embedded-production-large-a-")),
      Promise.resolve(Scratch.directory("embedded-production-large-b-")),
    ]);
    const first = new ConvexEmbeddedClient({
      modules: { documents },
      path: join(directories[0]!, "embedded.sqlite3"),
      schema,
      url: remoteUrl,
    });
    await first.open();
    const stopFirst = first.watch(api.documents.read, { prefix }).onUpdate(() => undefined);
    let second: ConvexEmbeddedClient | undefined;
    let stopSecond: (() => void) | undefined;
    try {
      const [local] = await waitUntil(
        () => first.query(api.documents.read, { slug: prefix }),
        (value) => value.length > 0,
        "large checkpoint source pull",
      );
      if (!local) throw new Error("Large checkpoint source document disappeared.");
      // The deployment folds a checkpoint once a field's history reaches a fold height (every
      // 32 groups), so the edits run until one lands.
      const edits = 32;
      for (let edit = 0; edit < edits; edit += 1) {
        await first.mutation(api.documents.write, {
          id: local._id,
          splices: [{ delete: 0, index: 1, insert: "X" }],
        });
      }
      const expectedText = `${text.slice(0, 1)}${"X".repeat(edits)}${text.slice(1)}`;
      await waitUntil(
        () => hosted.query(api.documents.read, { id: document._id }),
        (value) => value[0]?.title === expectedText,
        "large checkpoint hosted replay",
        60_000,
      );
      const checkpointBytes = () =>
        openPage(hosted, { functionName: "documents:read", args: { prefix }, runtime }).then(
          (result) =>
            result.merge.find((field) => field.field === "title" && field.rowId === document._id)
              ?.checkpoint?.bytes ?? 0,
        );
      expect(
        await waitUntil(
          checkpointBytes,
          (bytes) => bytes > BLOB_CHUNK_BYTES,
          "multi-chunk checkpoint",
          60_000,
        ),
      ).toBeGreaterThan(BLOB_CHUNK_BYTES);

      second = new ConvexEmbeddedClient({
        modules: { documents },
        path: join(directories[1]!, "embedded.sqlite3"),
        schema,
        url: remoteUrl,
      });
      await second.open();
      stopSecond = second.watch(api.documents.read, { prefix }).onUpdate(() => undefined);
      const [fresh] = await waitUntil(
        () => second!.query(api.documents.read, { slug: prefix }),
        (value) => value[0]?.title === expectedText,
        "multi-chunk checkpoint pull",
        60_000,
      );
      if (!fresh) throw new Error("Fresh client did not retain the large checkpoint document.");
      expect(fresh.title).toBe(expectedText);
    } finally {
      stopSecond?.();
      await second?.close();
      stopFirst();
      await first.close();
      await hosted.mutation(api.documents.del, { id: document._id });
      await Promise.all(
        directories.map((directory) => rm(directory, { recursive: true, force: true })),
      );
    }
  }, 180_000);

  test("resolves an offline pagination boundary before retaining the hosted page", async () => {
    const hosted = new ConvexHttpClient(remoteUrl);
    const prefix = `production-cursor-${crypto.randomUUID()}`;
    const directory = await Promise.resolve(Scratch.directory("embedded-production-cursor-"));
    const path = join(directory, "embedded.sqlite3");
    let offline: ConvexEmbeddedClient | undefined;
    let live: ConvexEmbeddedClient | undefined;
    let stopLive: (() => void) | undefined;
    let stopEvents: (() => void) | undefined;
    const remoteEvents: unknown[] = [];
    let hostedDocuments: Array<FunctionReturnType<typeof api.documents.read>[number]> = [];
    try {
      offline = new ConvexEmbeddedClient({ modules: { documents }, path, schema });
      await offline.open();
      await Promise.all(
        ["1", "2", "3"].map((suffix) =>
          offline!.mutation(api.documents.write, {
            slug: `${prefix}-${suffix}`,
            title: `${prefix}-${suffix}`,
          }),
        ),
      );
      const first = await offline.query(pageDocuments, {
        paginationOpts: { cursor: null, numItems: 1 },
        prefix,
      });
      expect(first.page).toHaveLength(1);
      await offline.close();
      offline = undefined;

      live = new ConvexEmbeddedClient({ modules: { documents }, path, schema, url: remoteUrl });
      await live.open();
      stopEvents = live.trace.subscribe((span) => {
        if (span.name === "remote.tick" && span.end !== undefined) remoteEvents.push(span);
      });
      expect(await live.query(api.documents.read, { prefix })).toHaveLength(3);
      const args = {
        paginationOpts: { cursor: first.continueCursor, numItems: 1 },
        prefix,
      };
      stopLive = live.watch(pageDocuments, args).onUpdate(() => undefined);
      try {
        hostedDocuments = await waitUntil(
          () => hosted.query(api.documents.read, { prefix }),
          (value) => value.length === 3,
          "offline document replay",
        );
      } catch (error) {
        throw new Error(
          `Offline replay did not settle: ${JSON.stringify({
            cause: error instanceof Error ? error.message : String(error),
            connection: live.connection.get(),
            local: (await live.query(api.documents.read, { prefix })).length,
            remoteEvents,
          })}`,
        );
      }
      let second: DocumentPage;
      try {
        second = await waitUntil(
          () => live!.query(pageDocuments, args),
          (value) => value.page[0]?.title === `${prefix}-2`,
          "hosted cursor resolution",
        );
      } catch (error) {
        throw new Error(
          `Hosted cursor did not resolve locally: ${JSON.stringify({
            cause: error instanceof Error ? error.message : String(error),
            current: await live.query(pageDocuments, args),
            remoteEvents,
          })}`,
        );
      }
      const updatedAt = readTime() + 1_000;
      await hosted.mutation(api.documents.write, {
        id: hostedDocuments[1]!._id,
        updatedAt,
      });
      let transitioned: DocumentPage;
      try {
        transitioned = await waitUntil(
          () => live!.query(pageDocuments, args),
          (value) => value.page[0]?.updatedAt === updatedAt,
          "retained cursor transition",
        );
      } catch (error) {
        throw new Error(
          `Retained cursor did not transition locally: ${JSON.stringify({
            cause: error instanceof Error ? error.message : String(error),
            current: await live.query(pageDocuments, args),
            hosted: await hosted.query(api.documents.read, { prefix }),
            connection: live.connection.get(),
            remoteEvents,
          })}`,
        );
      }
      expect(second.page[0]?._id).toBe(transitioned.page[0]?._id);
    } finally {
      stopEvents?.();
      stopLive?.();
      await live?.close();
      await offline?.close();
      await Promise.all(
        hostedDocuments.map((document) => hosted.mutation(api.documents.del, { id: document._id })),
      );
      await rm(directory, { recursive: true, force: true });
    }
  }, 45_000);
});

async function stableCount(read: () => number, quietMs = 250, timeoutMs = 2_000): Promise<number> {
  const deadline = getTimerTime() + timeoutMs;
  let value = read();
  let unchangedSince = getTimerTime();
  while (getTimerTime() < deadline) {
    await new Promise((resolve) => setTimeout(resolve, 25));
    const next = read();
    if (next !== value) {
      value = next;
      unchangedSince = getTimerTime();
    } else if (getTimerTime() - unchangedSince >= quietMs) {
      return value;
    }
  }
  throw new Error("Timed out waiting for the retained-query callback baseline.");
}
