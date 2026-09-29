import { ConvexHttpClient } from "convex/browser";
import { type FunctionReturnType, makeFunctionReference } from "convex/server";
import { rm } from "node:fs/promises";
import { join } from "node:path";
import { describe, expect, test } from "vitest";
import { Scratch } from "../testkit/scratch";

import { api } from "../fixture/convex/_generated/api";
import * as documents from "../fixture/convex/documents";
import * as rev from "../fixture/convex/rev";
import * as schedule from "../fixture/convex/schedule";
import * as files from "../fixture/convex/files";
import schema from "../../../../demos/app/convex/schema";
import { hashDocument, hashValue } from "../../src/lib/hash";
import { ConvexEmbeddedClient } from "../../src/node/client";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { getTimerTime } from "../../src/lib/time";
import { fixtureAdminKey, fixtureRemoteUrl, openPage } from "../testkit/remote";
import { waitUntil } from "../testkit/runtime";
import { read as readTime } from "../testkit/time";
import { seedDocument } from "../testkit/seed";

const remoteUrl = fixtureRemoteUrl();
const testRuntime = {
  schemaHash: "test",
  moduleGraphHash: "test",
  contractId: CURRENT_WIRE_CONTRACT_ID,
};

async function createHostedText(prefix: string) {
  const hosted = new ConvexHttpClient(remoteUrl);
  const slug = `${prefix}-${crypto.randomUUID()}`;
  const created = await seedDocument({ slug, title: "abc", updatedAt: readTime() });
  return { hosted, slug, created };
}

/** The key lists of every object in `value` whose fields are not in ascending name order. */
function unordered(value: unknown): string[][] {
  if (Array.isArray(value)) return value.flatMap((item) => unordered(item));
  if (value === null || typeof value !== "object" || value instanceof ArrayBuffer) return [];
  const keys = Object.keys(value);
  const sorted = [...keys].sort();
  const own = keys.some((key, index) => key !== sorted[index]) ? [keys] : [];
  return [...own, ...keys.flatMap((key) => unordered(Reflect.get(value, key)))];
}

async function openRemoteClient(directory: string): Promise<ConvexEmbeddedClient> {
  const client = new ConvexEmbeddedClient({
    modules: { documents, files, rev, schedule },
    path: join(directory, "embedded.sqlite3"),
    schema,
    url: remoteUrl,
  });
  await client.open();
  return client;
}

type PushArgs = {
  kind: "mutation";
  replicaId: string;
  commitSeq: bigint;
  consumedSeq: bigint;
  mutationId: string;
  replayId: string;
  logicalFingerprint: string;
  runtime: typeof testRuntime;
  functionName: string;
  args: unknown;
  resultHash: string;
  inserts: Array<{ mutationId: string; ordinal: number; table: string }>;
  reads: Array<Record<string, unknown>>;
  mutationTime: number;
  randomSeed: string;
  schedules: Array<{ mutationId: string; ordinal: number }>;
  uploads: Array<{ mutationId: string; ordinal: number }>;
  afterImages: Array<Record<string, unknown>>;
  merge: Array<Record<string, unknown>>;
  revisionCheckpoints: Array<Record<string, unknown>>;
};
type PushResult = {
  mutationId: string;
  outcome: "applied" | "conflict" | "rejected" | "rebase";
  inserts: Array<{ ordinal: number; table: string; id: string }>;
  schedules: Array<{ ordinal: number; id: string }>;
  uploads: Array<{ ordinal: number; url: string }>;
  revisions: Array<{ table: string; rowId: string; revId: string }>;
  merge: unknown[];
  authoritative: unknown[];
};
type RemoteDocument = FunctionReturnType<typeof api.documents.read>[number];
/** Every merge field on `documents`. The server omits all of them from a row's plain hash. */
const documentMergeFields = ["body", "title"];

/** A delivery identity as the lexicon spells one: nonzero, 16 bytes, lowercase hex. */
function replica(): string {
  return crypto.randomUUID().replaceAll("-", "");
}

async function runPush(client: ConvexHttpClient, args: PushArgs): Promise<PushResult> {
  return (await client.mutation(api.embedded.push, { request: args as never })) as PushResult;
}

async function waitForLocalDocument(
  client: ConvexEmbeddedClient,
  slug: string,
  label: string,
): Promise<RemoteDocument> {
  const document = await waitUntil(
    () => client.query(api.documents.read, { slug }).then((rows) => rows[0]),
    (value) => value !== undefined,
    label,
    15_000,
  );
  if (!document) throw new Error(`Timed out waiting for ${label}.`);
  return document;
}

async function waitForHostedTitle(
  client: ConvexHttpClient,
  id: RemoteDocument["_id"],
  title: string,
): Promise<RemoteDocument> {
  const document = await waitUntil(
    () => client.query(api.documents.read, { id }).then((rows) => rows[0]),
    (value) => value?.title === title,
    `hosted title ${JSON.stringify(title)}`,
    15_000,
  );
  if (!document) throw new Error(`Timed out waiting for hosted title ${JSON.stringify(title)}.`);
  return document;
}

async function pushArgs(input: {
  replicaId?: string;
  commitSeq?: bigint;
  consumedSeq?: bigint;
  mutationId: string;
  replayId?: string;
  logicalFingerprint?: string;
  functionName: string;
  args: unknown;
  result?: unknown;
  inserts?: PushArgs["inserts"];
  reads?: PushArgs["reads"];
  schedules?: PushArgs["schedules"];
  uploads?: PushArgs["uploads"];
  afterImages?: PushArgs["afterImages"];
  merge?: PushArgs["merge"];
  revisionCheckpoints?: PushArgs["revisionCheckpoints"];
  mutationTime?: number;
}): Promise<PushArgs> {
  return {
    kind: "mutation",
    replicaId: input.replicaId ?? replica(),
    commitSeq: input.commitSeq ?? 1n,
    consumedSeq: input.consumedSeq ?? 0n,
    mutationId: input.mutationId,
    replayId: input.replayId ?? input.mutationId,
    logicalFingerprint: input.logicalFingerprint ?? input.mutationId,
    runtime: testRuntime,
    functionName: input.functionName,
    args: input.args,
    resultHash: await hashValue(input.result ?? null),
    inserts: input.inserts ?? [],
    reads: input.reads ?? [],
    mutationTime: input.mutationTime ?? readTime(),
    randomSeed: input.mutationId,
    schedules: input.schedules ?? [],
    uploads: input.uploads ?? [],
    afterImages: input.afterImages ?? [],
    merge: input.merge ?? [],
    revisionCheckpoints: input.revisionCheckpoints ?? [],
  };
}

describe("current real Convex vertical slice", () => {
  test("rejects a stale wire revision before reading or replaying app data", async () => {
    const hosted = new ConvexHttpClient(remoteUrl);
    await expect(
      openPage(hosted, {
        functionName: "documents:read",
        args: { limit: 1 },
        runtime: {
          ...testRuntime,
          contractId: "sha256:unknown-contract" as never,
        },
      }),
    ).rejects.toThrow(/ArgumentValidationError[\s\S]*contractId: "sha256:unknown-contract"/);
  });

  test("routes actions and hosted-only functions through Convex", async () => {
    const offlineDirectory = await Promise.resolve(Scratch.directory("embedded-offline-"));
    const offline = new ConvexEmbeddedClient({
      modules: { documents, files, rev, schedule },
      path: join(offlineDirectory, "embedded.sqlite3"),
      schema,
    });
    await offline.open();
    try {
      await expect(offline.action(api.hosted.echo, { value: "offline" })).rejects.toMatchObject({
        code: "EMBEDDED_OFFLINE",
      });
    } finally {
      await offline.close();
      await rm(offlineDirectory, { recursive: true, force: true });
    }

    const directory = await Promise.resolve(Scratch.directory("embedded-hosted-"));
    const client = await openRemoteClient(directory);
    try {
      expect(await client.action(api.hosted.echo, { value: "hosted" })).toBe("hosted");
      const validationError = await client.action(api.hosted.echo, { value: 42 as never }).then(
        () => undefined,
        (error: unknown) => error,
      );
      expect(validationError).toBeInstanceOf(Error);
      expect(validationError).not.toMatchObject({
        name: "ConvexEmbeddedHostedWriteIndeterminateError",
      });
    } finally {
      await client.close();
      await rm(directory, { recursive: true, force: true });
    }
  }, 20_000);

  test("dispatches a single documents:write intent and rejects ambiguous combinations", async () => {
    const directory = await Promise.resolve(Scratch.directory("embedded-write-intent-"));
    const client = new ConvexEmbeddedClient({
      modules: { documents, files, rev, schedule },
      path: join(directory, "embedded.sqlite3"),
      schema,
    });
    await client.open();
    try {
      const created = await client.mutation(api.documents.write, {});
      const id = created._id;

      expect(created.title).toBe("Untitled");

      const slugged = await client.mutation(api.documents.write, { id, slug: "intent-slug" });
      expect(slugged.slug).toBe("intent-slug");
      const patched = await client.mutation(api.documents.write, { id, updatedAt: 123 });
      expect(patched).toMatchObject({ slug: "intent-slug", updatedAt: 123 });
      const spliced = await client.mutation(api.documents.write, {
        id,
        splices: [{ index: 0, delete: "Untitled".length, insert: "Flushed" }],
      });
      expect(spliced.title).toBe("Flushed");

      await expect(client.mutation(api.documents.write, { id, title: "conflict" })).rejects.toThrow(
        /title is create-only/,
      );
      await expect(
        client.mutation(api.documents.write, {
          id,
          splices: [{ index: 0, delete: 0, insert: "x" }],
          slug: "conflict",
        }),
      ).rejects.toThrow(/slug change must be the only edit/);
      await expect(
        client.mutation(api.documents.write, {
          id,
          splices: [{ index: 0, delete: 0, insert: "x" }],
          updatedAt: 5,
        }),
      ).rejects.toThrow(/separate edits/);
      await expect(client.mutation(api.documents.write, { id })).rejects.toThrow(
        /An update requires splices, slug, or updatedAt/,
      );
    } finally {
      await client.close();
      await rm(directory, { recursive: true, force: true });
    }
  }, 20_000);

  test("bounds filtered operational scans and revision history pages", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const prefix = `cut4-${crypto.randomUUID()}`;
    const identityKey = `identity-${prefix}`;
    const replicaOfTest = replica();
    const revisionIds: Array<{ revId: string; rowId: string; table: string }> = [];
    let documentId: string | undefined;

    const commit = async (
      outcome: "applied" | "conflict" | "rejected",
      revisions: Array<
        | { content: "value"; table: string; rowId: string; value: unknown }
        | { content: "deleted"; table: string; rowId: string }
      > = [],
      replicaId = replicaOfTest,
      commitSeq = 1n,
      consumedSeq = 0n,
    ) => {
      const mutationId = crypto.randomUUID();
      const result = await client.mutation(api.seed.commit, {
        identityKey,
        replicaId,
        commitSeq,
        consumedSeq,
        mutationId,
        outcome,
        revisions,
      });
      return { mutationId, result };
    };

    try {
      const document = await seedDocument({
        slug: prefix,
        title: prefix,
      });
      documentId = document._id;
      const retained = await commit(
        "conflict",
        Array.from({ length: 3 }, (_, index) => ({
          content: "value" as const,
          table: "documents",
          rowId: document._id,
          value: { index },
        })),
      );
      // The canonical value encoding orders fields by name; Convex returns every object that way
      // too, whatever order the function built it in, so the device and the deployment agree.
      expect(unordered(retained.result)).toEqual([]);
      for (const revision of retained.result.revisions) {
        expect(revision).toMatchObject({ rowId: document._id, table: "documents" });
        revisionIds.push(revision);
      }
      await commit("applied");

      const firstRevisionPage = await client.query(api.rev.list, {
        where: { id: document._id },
        paginationOpts: { cursor: null, numItems: 2 },
      });
      expect(firstRevisionPage).toMatchObject({ isDone: false, page: expect.any(Array) });
      expect(firstRevisionPage.page).toHaveLength(2);
      const secondRevisionPage = await client.query(api.rev.list, {
        where: { id: document._id },
        paginationOpts: { cursor: firstRevisionPage.continueCursor, numItems: 2 },
      });
      expect(secondRevisionPage).toMatchObject({ isDone: true, page: [expect.any(Object)] });
      expect([...firstRevisionPage.page, ...secondRevisionPage.page]).toHaveLength(3);
      expect(unordered([firstRevisionPage, secondRevisionPage])).toEqual([]);

      const savepoints: Array<{ revId: string }> = [];
      for (let count = 1; count <= 3; count += 1) {
        const rev = await client.mutation(api.rev.create, { id: document._id });
        savepoints.push(rev);
        revisionIds.push({ revId: rev.revId, rowId: document._id, table: "documents" });
        const page = await client.query(api.rev.list, {
          where: { id: document._id },
          paginationOpts: { cursor: null, numItems: 2 },
        });
        expect(page.page).toHaveLength(2);
        expect(page.isDone).toBe(false);
        expect(page.page[0]?.revId).toBe(rev.revId);
      }
      const history: string[] = [];
      let cursor: string | null = null;
      for (let pages = 0; pages < 8; pages += 1) {
        const page: { page: Array<{ revId: string }>; isDone: boolean; continueCursor: string } =
          await client.query(api.rev.list, {
            where: { id: document._id },
            paginationOpts: { cursor, numItems: 2 },
          });
        expect(page.page.length).toBeLessThanOrEqual(2);
        history.push(...page.page.map(({ revId }) => revId));
        if (page.isDone) break;
        cursor = page.continueCursor;
      }
      expect(new Set(history)).toEqual(new Set(revisionIds.map(({ revId }) => revId)));
      await expect(
        client.query(api.rev.list, {
          where: { id: document._id },
          paginationOpts: { cursor: null, numItems: 65 },
        }),
      ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });
    } finally {
      for (const revision of revisionIds) {
        await client.mutation(api.rev.remove, {
          id: revision.rowId as never,
          revId: revision.revId,
          numItems: 2,
        });
      }
      if (documentId !== undefined) {
        await client.mutation(api.documents.del, { id: documentId as never });
      }
    }
  }, 30_000);

  test("composes first-party migrations beside the replicated functions", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const prefix = `migration-${crypto.randomUUID()}`;
    const document = await seedDocument({
      slug: prefix,
      title: prefix,
      updatedAt: -123,
    });
    const operator = new ConvexHttpClient(remoteUrl);
    operator.setAdminAuth(fixtureAdminKey());
    await operator.mutation(makeFunctionReference<"mutation">("migrations:run"), { reset: true });

    const migrated = await waitUntil(
      () => client.query(api.documents.read, { id: document._id }).then((rows) => rows[0]),
      (value) => value?.updatedAt === 123,
      "the migration's normalized row",
      15_000,
    );
    expect(migrated).toMatchObject({ title: prefix, updatedAt: 123 });
    const pulled = await openPage(client, {
      functionName: "documents:read",
      args: { id: document._id },
      runtime: testRuntime,
    });
    expect(pulled.changes).toContainEqual(
      expect.objectContaining({
        fields: expect.objectContaining({ slug: prefix, updatedAt: 123 }),
        op: "put",
        rowId: document._id,
      }),
    );
    await client.mutation(api.documents.del, { id: document._id });
  }, 20_000);

  test("replays one local Node mutation through the native remote", async () => {
    const directory = await Promise.resolve(Scratch.directory("embedded-native-"));
    const slug = `native-${crypto.randomUUID()}`;
    const hosted = new ConvexHttpClient(remoteUrl);
    const client = await openRemoteClient(directory);
    const events: unknown[] = [];
    const stopEvents = client.trace.subscribe((span) => {
      if (span.end === undefined || !span.name.startsWith("remote.")) return;
      events.push(span);
      if (events.length > 40) events.shift();
    });
    const watch = client.watch(api.documents.read, { prefix: slug });
    const stop = watch.onUpdate(() => undefined);
    let hostedId: string | undefined;
    try {
      const local = await client.mutation(api.documents.write, {
        slug,
        title: "abc",
        updatedAt: readTime(),
      });
      let deadline = getTimerTime() + 15_000;
      let remote = (await hosted.query(api.documents.read, { slug }))[0];
      while (!remote && getTimerTime() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 100));
        remote = (await hosted.query(api.documents.read, { slug }))[0];
      }
      expect(remote).not.toBeNull();
      if (!remote) throw new Error("Native replay did not reach hosted Convex.");
      hostedId = remote._id;
      expect(remote.title).toBe("abc");
      expect(remote._id).not.toBe(local._id);
      const locallySpliced = await client.mutation(api.documents.write, {
        id: local._id,
        splices: [{ index: 1, delete: 0, insert: "X" }],
      });
      expect(locallySpliced.title).toBe("aXbc");
      deadline = getTimerTime() + 15_000;
      while (remote.title !== "aXbc" && getTimerTime() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 100));
        remote = (await hosted.query(api.documents.read, { slug }))[0];
        if (!remote) throw new Error("Native merge target disappeared from hosted Convex.");
      }
      expect(remote.title, JSON.stringify(events)).toBe("aXbc");
    } finally {
      stopEvents();
      stop();
      await client.close();
      if (hostedId !== undefined) {
        await hosted.mutation(api.documents.del, { id: hostedId as never });
      }
      await rm(directory, { recursive: true, force: true });
    }
  }, 20_000);

  test("watches a server-only query through the hosted Convex subscription", async () => {
    const directory = await Promise.resolve(Scratch.directory("embedded-hosted-watch-"));
    const slug = `hosted-watch-${crypto.randomUUID()}`;
    const hosted = new ConvexHttpClient(remoteUrl);
    const created = await seedDocument({
      slug,
      title: "hosted watch",
      updatedAt: readTime(),
    });
    const client = await openRemoteClient(directory);
    const listWatch = client.watch(api.documents.read, { prefix: slug });
    const stopList = listWatch.onUpdate(() => undefined);
    let stopHistory: (() => void) | undefined;
    try {
      const local = await waitForLocalDocument(client, slug, "hosted-watch document");

      const history = client.watch(api.rev.list, {
        where: { id: local._id },
        paginationOpts: { cursor: null, numItems: 10 },
      });
      let latest: { page: Array<{ revId: string }> } | undefined;
      stopHistory = history.onUpdate(() => {
        latest = history.localQueryResult();
      });

      const revision = await hosted.mutation(api.rev.create, { id: created._id });
      const updateDeadline = getTimerTime() + 15_000;
      while (
        !latest?.page.some((row) => row.revId === revision.revId) &&
        getTimerTime() < updateDeadline
      ) {
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      expect(latest?.page).toContainEqual(expect.objectContaining({ revId: revision.revId }));
    } finally {
      stopHistory?.();
      stopList();
      await client.close();
      await hosted.mutation(api.documents.del, { id: created._id });
      await rm(directory, { recursive: true, force: true });
    }
  }, 25_000);

  test("rebases concurrent merge edits by pulling opaque payloads and retrying", async () => {
    const { hosted, slug, created } = await createHostedText("merge-rebase");
    const directories = await Promise.all([
      Promise.resolve(Scratch.directory("embedded-merge-a-")),
      Promise.resolve(Scratch.directory("embedded-merge-b-")),
    ]);
    const clients = await Promise.all(directories.map(openRemoteClient));
    const events: unknown[][] = clients.map(() => []);
    const stopEvents = clients.map((client, index) =>
      client.trace.subscribe((span) => {
        if (span.end === undefined || !span.name.startsWith("remote.")) return;
        events[index]!.push(span);
        if (events[index]!.length > 20) events[index]!.shift();
      }),
    );
    const watches = clients.map((client) => {
      const watch = client.watch(api.documents.read, { prefix: slug });
      return watch.onUpdate(() => undefined);
    });
    try {
      const local = await Promise.all(
        clients.map(async (client) => {
          const deadline = getTimerTime() + 15_000;
          let row = (await client.query(api.documents.read, { slug }))[0];
          while (!row && getTimerTime() < deadline) {
            await new Promise((resolve) => setTimeout(resolve, 100));
            row = (await client.query(api.documents.read, { slug }))[0];
          }
          if (!row) {
            throw new Error(
              `merge test client did not pull the hosted document: ${JSON.stringify(events)}`,
            );
          }
          return row;
        }),
      );
      await Promise.all([
        clients[0]!.mutation(api.documents.retitle, {
          id: local[0]!._id,
          index: 1,
          delete: 0,
          insert: "A",
        }),
        clients[1]!.mutation(api.documents.retitle, {
          id: local[1]!._id,
          index: 1,
          delete: 0,
          insert: "B",
        }),
      ]);
      const deadline = getTimerTime() + 15_000;
      let remote = (await hosted.query(api.documents.read, { id: created._id }))[0];
      while (
        remote &&
        (!remote.title.includes("A") || !remote.title.includes("B")) &&
        getTimerTime() < deadline
      ) {
        await new Promise((resolve) => setTimeout(resolve, 100));
        remote = (await hosted.query(api.documents.read, { id: created._id }))[0];
      }
      expect(remote?.title).toHaveLength(5);
      expect(remote?.title).toContain("A");
      expect(remote?.title).toContain("B");
      const hostedTitle = remote?.title;
      const convergenceDeadline = getTimerTime() + 15_000;
      let converged = await Promise.all(
        clients.map((client) => client.query(api.documents.read, { slug }).then((rows) => rows[0])),
      );
      while (
        converged.some((row) => row?.title !== hostedTitle) &&
        getTimerTime() < convergenceDeadline
      ) {
        await new Promise((resolve) => setTimeout(resolve, 100));
        converged = await Promise.all(
          clients.map((client) =>
            client.query(api.documents.read, { slug }).then((rows) => rows[0]),
          ),
        );
      }
      expect(
        converged.map((row) => row?.title),
        JSON.stringify(events),
      ).toEqual([hostedTitle, hostedTitle]);
    } finally {
      stopEvents.forEach((stop) => stop());
      watches.forEach((stop) => stop());
      await Promise.all(clients.map((client) => client.close()));
      await hosted.mutation(api.documents.del, { id: created._id });
      await Promise.all(
        directories.map((directory) => rm(directory, { recursive: true, force: true })),
      );
    }
  }, 25_000);

  // Needs a deployment: written against the hosted fixture, not run in this session.
  test("delivers the effects one mutation applied to one field to another replica", async () => {
    const { hosted, slug, created } = await createHostedText("merge-run");
    const directories = await Promise.all([
      Promise.resolve(Scratch.directory("embedded-run-a-")),
      Promise.resolve(Scratch.directory("embedded-run-b-")),
    ]);
    const clients = await Promise.all([
      openRemoteClient(directories[0]),
      openRemoteClient(directories[1]),
    ]);
    const [author, replica] = clients;
    const watches = clients.map((client) =>
      client.watch(api.documents.read, { prefix: slug }).onUpdate(() => undefined),
    );
    try {
      const [authored] = await Promise.all([
        waitForLocalDocument(author, slug, `document ${slug}`),
        waitForLocalDocument(replica, slug, `document ${slug}`),
      ]);
      // Two splices in one mutation are two effects the deployment appends at one cursor.
      await author.mutation(api.documents.write, {
        id: authored._id,
        splices: [
          { index: 3, delete: 0, insert: "C" },
          { index: 0, delete: 0, insert: "X" },
        ],
      });
      await waitForHostedTitle(hosted, created._id, "XabcC");
      const replicated = await waitUntil(
        () => replica.query(api.documents.read, { slug }).then((rows) => rows[0]),
        (row) => row?.title === "XabcC",
        "the second replica's title",
        15_000,
      );
      expect(replicated?.title).toBe("XabcC");
      expect(replica.connection.get().replication.status).toBe("online");
    } finally {
      watches.forEach((stop) => stop());
      await Promise.all(clients.map((client) => client.close()));
      await hosted.mutation(api.documents.del, { id: created._id });
      await Promise.all(
        directories.map((directory) => rm(directory, { recursive: true, force: true })),
      );
    }
  }, 25_000);

  // Needs a deployment: written against the hosted fixture, not run in this session.
  test("verifies an unlimited range read and conflicts only when its contents move", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const prefix = `collect-${crypto.randomUUID()}`;
    const document = await seedDocument({
      title: prefix,
      slug: prefix,
      updatedAt: readTime(),
    });
    const witness = async () => ({
      kind: "range",
      table: "documents",
      index: "by_slug",
      equality: [],
      lower: { field: "slug", value: prefix, inclusive: true },
      upper: { field: "slug", value: `${prefix}\uffff`, inclusive: false },
      order: "asc",
      membersHash: await hashValue(
        await Promise.all(
          (await client.query(api.documents.read, { prefix })).map(
            async (row: Record<string, unknown> & { _id: string }) => ({
              id: row._id,
              hash: await hashDocument(row, documentMergeFields),
            }),
          ),
        ),
      ),
    });
    // `write` returns the row's summary; the replay compares its canonical form, in which the id
    // and creation time are the argument's and the collaborative title is the field itself.
    const summary = (updatedAt: number) => ({
      _creationTime: { kind: "argumentCreationTime", table: "documents", path: "/id" },
      _id: { kind: "argument", table: "documents", path: "/id" },
      slug: prefix,
      title: { kind: "merge", table: "documents", field: "title" },
      updatedAt,
    });
    const push = async (reads: Array<Record<string, unknown>>, updatedAt: number) =>
      await runPush(
        client,
        await pushArgs({
          mutationId: crypto.randomUUID(),
          functionName: "documents:write",
          args: { id: document._id, updatedAt },
          result: summary(updatedAt),
          reads,
        }),
      );
    const unchanged = await witness();
    await seedDocument({
      title: `${prefix} sibling`,
      slug: `${prefix}-sibling`,
      updatedAt: readTime(),
    });
    expect((await push([await witness()], document.updatedAt + 1_000)).outcome).toBe("applied");
    expect((await push([unchanged], document.updatedAt + 2_000)).outcome).toBe("conflict");
    for (const row of await client.query(api.documents.read, { prefix })) {
      await client.mutation(api.documents.del, { id: row._id });
    }
  });

  test("carries opaque merge checkpoints through app-authorized savepoint replay", async () => {
    const hosted = new ConvexHttpClient(remoteUrl);
    const slug = `merge-revision-${crypto.randomUUID()}`;
    const created = await seedDocument({
      slug,
      title: "seed",
      updatedAt: readTime(),
    });
    const directory = await Promise.resolve(Scratch.directory("embedded-merge-revision-"));
    const client = await openRemoteClient(directory);
    const watch = client.watch(api.documents.read, { prefix: slug });
    const stop = watch.onUpdate(() => undefined);
    let acceptedPushes = 0;
    let received = 0;
    const remoteErrors: string[] = [];
    const remoteTicks: unknown[] = [];
    const stopEvents = client.trace.subscribe((span) => {
      if (span.name !== "remote.tick" || span.end === undefined) return;
      const counter = (key: string) => Number(span.attributes[key] ?? 0);
      acceptedPushes += counter("push.accepted");
      received += counter("received");
      if (span.attributes["pull.attempted"] !== undefined) {
        remoteTicks.push({
          pullAttempted: counter("pull.attempted"),
          pushAccepted: counter("push.accepted"),
          pushAttempted: counter("push.attempted"),
          pushRebases: counter("push.rebases"),
          received: counter("received"),
          sent: counter("sent"),
        });
      }
      if (span.error) remoteErrors.push(span.error);
    });
    try {
      const local = await waitForLocalDocument(client, slug, "merge revision document");
      const receivedAfterInitialPull = received;

      await client.mutation(api.documents.write, {
        id: local._id,
        splices: [{ index: 4, delete: 0, insert: " saved" }],
      });
      const editDeadline = getTimerTime() + 15_000;
      while (
        (acceptedPushes < 1 || received <= receivedAfterInitialPull) &&
        getTimerTime() < editDeadline
      ) {
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      expect(acceptedPushes).toBeGreaterThanOrEqual(1);
      expect(received).toBeGreaterThan(receivedAfterInitialPull);
      expect(remoteErrors).toEqual([]);
      await new Promise((resolve) => setTimeout(resolve, 100));

      // rev.create is replicated: the device takes the savepoint and the deployment's replay
      // holds the same revision under the same id.
      await waitForHostedTitle(hosted, created._id, "seed saved");
      const revision = await client.mutation(api.rev.create, { id: local._id });
      expect(remoteErrors).toEqual([]);
      expect(
        await waitUntil(
          () => hosted.query(api.rev.get, { id: created._id, revId: revision.revId }),
          (held) => held !== null,
          "the savepoint replayed on the deployment",
          15_000,
        ),
      ).toMatchObject({
        // A device's savepoint snapshots every declared field, an empty one as empty.
        merge: expect.arrayContaining([expect.objectContaining({ field: "title", kind: "text" })]),
        rowId: created._id,
        value: { slug },
      });

      await client.mutation(api.documents.write, {
        id: local._id,
        splices: [{ index: 10, delete: 0, insert: " later" }],
      });
      const laterDeadline = getTimerTime() + 15_000;
      while (acceptedPushes < 2 && getTimerTime() < laterDeadline) {
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      expect(acceptedPushes, JSON.stringify(remoteTicks.slice(-20))).toBeGreaterThanOrEqual(2);
      await waitForHostedTitle(hosted, created._id, "seed saved later");
      await new Promise((resolve) => setTimeout(resolve, 100));
      await client.mutation(api.rev.restore, { id: local._id, revId: revision.revId });
      expect(remoteErrors).toEqual([]);
      await waitForHostedTitle(hosted, created._id, "seed saved");
      const restored = await waitUntil(
        () => client.query(api.documents.read, { slug }).then((rows) => rows[0]),
        (row) => row?.title === "seed saved",
        "the restored title on the device",
        15_000,
      );
      expect(restored?.title).toBe("seed saved");
    } finally {
      stop();
      stopEvents();
      await client.close();
      await hosted.mutation(api.documents.del, { id: created._id });
      await rm(directory, { recursive: true, force: true });
    }
  }, 40_000);

  test("retains a deleted row's merge history for its revision", async () => {
    const { hosted, slug, created } = await createHostedText("merge-checkpoint");
    const directories = await Promise.all([
      Promise.resolve(Scratch.directory("embedded-checkpoint-a-")),
      Promise.resolve(Scratch.directory("embedded-checkpoint-b-")),
    ]);
    const first = await openRemoteClient(directories[0]!);
    const firstWatch = first.watch(api.documents.read, { prefix: slug });
    const stopFirst = firstWatch.onUpdate(() => undefined);
    let second: ConvexEmbeddedClient | undefined;
    let stopSecond: (() => void) | undefined;
    let removed = false;
    try {
      const local = await waitForLocalDocument(first, slug, "checkpoint source document");

      await first.mutation(api.documents.write, {
        id: local._id,
        splices: [{ index: 1, delete: 0, insert: "X" }],
      });
      let remote = await waitForHostedTitle(hosted, created._id, "aXbc");
      expect(remote?.title).toBe("aXbc");

      await first.mutation(api.documents.write, {
        id: local._id,
        splices: [{ index: 2, delete: 0, insert: "Y" }],
      });
      remote = await waitForHostedTitle(hosted, created._id, "aXYbc");
      expect(remote?.title).toBe("aXYbc");

      await first.mutation(api.documents.write, {
        id: local._id,
        splices: [{ index: 3, delete: 0, insert: "Z" }],
      });
      remote = await waitForHostedTitle(hosted, created._id, "aXYZbc");
      expect(remote?.title).toBe("aXYZbc");

      await first.mutation(api.documents.write, {
        id: local._id,
        splices: [{ index: 4, delete: 0, insert: "W" }],
      });
      remote = await waitForHostedTitle(hosted, created._id, "aXYZWbc");
      expect(remote?.title).toBe("aXYZWbc");
      second = await openRemoteClient(directories[1]!);
      const secondWatch = second.watch(api.documents.read, { prefix: slug });
      stopSecond = secondWatch.onUpdate(() => undefined);
      let deadline = getTimerTime() + 15_000;
      let pulled = (await second.query(api.documents.read, { slug }))[0];
      while (pulled?.title !== "aXYZWbc" && getTimerTime() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 100));
        pulled = (await second.query(api.documents.read, { slug }))[0];
      }
      expect(pulled?.title).toBe("aXYZWbc");
      expect((await hosted.query(api.documents.read, { id: created._id }))[0]?.title).toBe(
        "aXYZWbc",
      );
      const revision = await first.mutation(api.rev.create, { id: local._id });
      deadline = getTimerTime() + 15_000;
      let hostedRevision = await hosted.query(api.rev.get, {
        id: created._id,
        revId: revision.revId,
      });
      while (!hostedRevision && getTimerTime() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 100));
        hostedRevision = await hosted.query(api.rev.get, {
          id: created._id,
          revId: revision.revId,
        });
      }
      expect(hostedRevision?.merge).toEqual(
        expect.arrayContaining([expect.objectContaining({ field: "title", kind: "text" })]),
      );
      await first.mutation(api.documents.del, { id: local._id });
      removed = true;
      deadline = getTimerTime() + 15_000;
      while ((await hosted.query(api.documents.read, { id: created._id })).length > 0) {
        if (getTimerTime() >= deadline) throw new Error("Embedded delete did not settle remotely.");
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      expect(
        await hosted.query(api.rev.get, { id: created._id, revId: revision.revId }),
      ).toMatchObject({ revId: revision.revId });
      expect(
        (
          await hosted.query(api.rev.list, {
            where: { id: created._id },
            paginationOpts: { cursor: null, numItems: 10 },
          })
        ).page.map((row) => row.revId),
      ).toContain(revision.revId);
      expect(
        await hosted.mutation(api.rev.remove, {
          id: created._id,
          revId: revision.revId,
          numItems: 100,
        }),
      ).toMatchObject({ isDone: true });
    } finally {
      stopFirst();
      stopSecond?.();
      await Promise.all([first.close(), second?.close()]);
      if (!removed) await hosted.mutation(api.documents.del, { id: created._id });
      await Promise.all(
        directories.map((directory) => rm(directory, { recursive: true, force: true })),
      );
    }
  }, 30_000);

  test("executes a scheduled mutation once on the authoritative server", async () => {
    const hosted = new ConvexHttpClient(remoteUrl);
    const slug = `schedule-${crypto.randomUUID()}`;
    const created = await seedDocument({
      slug,
      title: slug,
      updatedAt: readTime(),
    });
    const directory = await Promise.resolve(Scratch.directory("embedded-schedule-"));
    const client = await openRemoteClient(directory);
    const watch = client.watch(api.documents.read, { prefix: slug });
    const stop = watch.onUpdate(() => undefined);
    try {
      const local = await waitForLocalDocument(client, slug, "scheduled document");

      await client.mutation(api.schedule.append, { id: local._id });
      expect((await client.query(api.documents.read, { slug }))[0]?.slug).toBe(slug);

      const remote = await waitUntil(
        () => hosted.query(api.documents.read, { id: created._id }).then((rows) => rows[0]),
        (value) => value?.slug === `${slug}!`,
        "the scheduled run on the deployment",
        15_000,
      );
      expect(remote).toMatchObject({ slug: `${slug}!`, title: slug });
      await new Promise((resolve) => setTimeout(resolve, 500));
      expect((await hosted.query(api.documents.read, { id: created._id }))[0]?.slug).toBe(
        `${slug}!`,
      );

      const converged = await waitUntil(
        () => client.query(api.documents.read, { prefix: slug }).then((rows) => rows[0]),
        (value) => value?.slug === `${slug}!`,
        "the scheduled run on the device",
        15_000,
      );
      expect(converged).toMatchObject({ slug: `${slug}!`, title: slug });
    } finally {
      stop();
      await client.close();
      await hosted.mutation(api.documents.del, { id: created._id });
      await rm(directory, { recursive: true, force: true });
    }
  }, 25_000);

  test("a scheduled run edits a field as the hosted writer", async () => {
    const hosted = new ConvexHttpClient(remoteUrl);
    const slug = `schedule-author-${crypto.randomUUID()}`;
    const created = await seedDocument({ slug, title: slug, updatedAt: readTime() });
    const directory = await Promise.resolve(Scratch.directory("embedded-schedule-author-"));
    const client = await openRemoteClient(directory);
    const watch = client.watch(api.documents.read, { prefix: slug });
    const stop = watch.onUpdate(() => undefined);
    try {
      const local = await waitForLocalDocument(client, slug, "scheduled author document");
      await client.mutation(api.schedule.retitle, { id: local._id });

      const remote = await waitUntil(
        () => hosted.query(api.documents.read, { id: created._id }).then((rows) => rows[0]),
        (value) => value?.title === `!${slug}`,
        "the scheduled author on the deployment",
        15_000,
      );
      expect(remote).toMatchObject({ slug, title: `!${slug}` });
      const converged = await waitUntil(
        () => client.query(api.documents.read, { prefix: slug }).then((rows) => rows[0]),
        (value) => value?.title === `!${slug}`,
        "the scheduled author on the device",
        15_000,
      );
      expect(converged).toMatchObject({ title: `!${slug}` });
    } finally {
      stop();
      await client.close();
      await hosted.mutation(api.documents.del, { id: created._id });
      await rm(directory, { recursive: true, force: true });
    }
  }, 25_000);

  test("maps and cancels a hosted schedule through its local ID", async () => {
    const hosted = new ConvexHttpClient(remoteUrl);
    const slug = `schedule-cancel-${crypto.randomUUID()}`;
    const created = await seedDocument({
      slug,
      title: slug,
      updatedAt: readTime(),
    });
    const directory = await Promise.resolve(Scratch.directory("embedded-schedule-cancel-"));
    const client = await openRemoteClient(directory);
    const watch = client.watch(api.documents.read, { prefix: slug });
    const stop = watch.onUpdate(() => undefined);
    let acceptedPushes = 0;
    let failedPushes = 0;
    let conflictPushes = 0;
    const remoteErrors: string[] = [];
    const stopEvents = client.trace.subscribe((span) => {
      if (span.name !== "remote.tick" || span.end === undefined) return;
      const counter = (key: string) => Number(span.attributes[key] ?? 0);
      acceptedPushes += counter("push.accepted");
      failedPushes += counter("push.failed");
      conflictPushes += counter("push.conflicts");
      if (span.error) remoteErrors.push(span.error);
    });
    try {
      const local = await waitForLocalDocument(client, slug, "schedule cancellation document");

      const scheduleId = await client.mutation(api.schedule.appendAfter, {
        id: local._id,
        delayMs: 15_000,
      });
      await client.mutation(api.schedule.cancel, { scheduleId });
      const settlementDeadline = getTimerTime() + 15_000;
      while (
        acceptedPushes + failedPushes + conflictPushes < 2 &&
        getTimerTime() < settlementDeadline
      ) {
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      expect(
        { acceptedPushes, conflictPushes, failedPushes, remoteErrors },
        "the schedule and cancellation pushes must both apply",
      ).toMatchObject({ acceptedPushes: 2, conflictPushes: 0, failedPushes: 0 });
      await new Promise((resolve) => setTimeout(resolve, 16_000));

      expect((await hosted.query(api.documents.read, { id: created._id }))[0]?.slug).toBe(slug);
    } finally {
      stop();
      stopEvents();
      await client.close();
      await hosted.mutation(api.documents.del, { id: created._id });
      await rm(directory, { recursive: true, force: true });
    }
  }, 40_000);

  test("replays generated upload URLs by ordinal", async () => {
    const directory = await Promise.resolve(Scratch.directory("embedded-upload-url-"));
    const client = await openRemoteClient(directory);
    const watch = client.watch(api.documents.read, { prefix: crypto.randomUUID() });
    const stop = watch.onUpdate(() => undefined);
    let acceptedPushes = 0;
    let attemptedPushes = 0;
    let failedPushes = 0;
    const remoteErrors: string[] = [];
    const stopEvents = client.trace.subscribe((span) => {
      if (span.name !== "remote.tick" || span.end === undefined) return;
      const counter = (key: string) => Number(span.attributes[key] ?? 0);
      acceptedPushes += counter("push.accepted");
      attemptedPushes += counter("push.attempted");
      failedPushes += counter("push.failed");
      if (span.error) remoteErrors.push(span.error);
    });
    try {
      const url = await client.mutation(api.files.generateUploadUrl, {});
      expect(url).toContain("upload");
      const deadline = getTimerTime() + 15_000;
      while (acceptedPushes < 1 && getTimerTime() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      expect(
        { acceptedPushes, attemptedPushes, failedPushes, remoteErrors },
        "the generated upload URL mutation must reach an accepted settlement",
      ).toMatchObject({ acceptedPushes: 1, attemptedPushes: 1, failedPushes: 0, remoteErrors: [] });
    } finally {
      stop();
      stopEvents();
      await client.close();
      await rm(directory, { recursive: true, force: true });
    }
  }, 20_000);

  test("journals a direct hosted mutation and pulls its query membership", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const prefix = `direct-${crypto.randomUUID()}`;
    const created = await seedDocument({
      title: prefix,
      slug: prefix,
      updatedAt: readTime(),
    });
    const pull = await openPage(client, {
      functionName: "documents:read",
      args: { prefix },
      runtime: testRuntime,
    });
    expect(pull.changes).toContainEqual(
      expect.objectContaining({ op: "put", rowId: created._id, table: "documents" }),
    );
    await client.mutation(api.documents.del, { id: created._id });
  });

  test("returns only merge payloads after the durable client frontier", async () => {
    const { hosted, slug, created } = await createHostedText("merge-delta");
    const directory = await Promise.resolve(Scratch.directory("embedded-merge-delta-"));
    const embedded = await openRemoteClient(directory);
    const events: unknown[] = [];
    const stopEvents = embedded.trace.subscribe((span) => {
      if (span.name === "remote.tick" && span.end !== undefined) events.push(span);
    });
    const stop = embedded.watch(api.documents.read, { prefix: slug }).onUpdate(() => undefined);
    const request = {
      functionName: "documents:read",
      args: { prefix: slug },
      runtime: testRuntime,
    };
    try {
      const local = await waitForLocalDocument(embedded, slug, "merge delta document");

      await embedded.mutation(api.documents.write, {
        id: local._id,
        splices: [{ index: 1, delete: 0, insert: "X" }],
      });
      let remote = await waitForHostedTitle(hosted, created._id, "aXbc");
      expect(remote?.title).toBe("aXbc");

      const first = await openPage(hosted, request);
      expect(first.members).toContainEqual({ rowId: created._id, table: "documents" });
      const firstField = first.merge.find(
        (field: any) => field.rowId === created._id && field.field === "title",
      );
      if (!firstField) throw new Error("Initial pull did not carry the merge title field.");
      // A field below its first fold travels as its recent effects rather than a checkpoint.
      expect(firstField.checkpoint ?? firstField.recent).toBeDefined();

      await embedded.mutation(api.documents.write, {
        id: local._id,
        splices: [{ index: 2, delete: 0, insert: "Y" }],
      });
      remote = await waitForHostedTitle(hosted, created._id, "aXYbc");
      expect(remote?.title, JSON.stringify(events)).toBe("aXYbc");

      const second = await openPage(hosted, request);
      expect(second.members).toEqual(first.members);
      const secondField = second.merge.find(
        (field: any) => field.rowId === created._id && field.field === "title",
      );
      expect(secondField?.latestCursor).not.toBe(firstField.latestCursor);
      const cursors = (field: typeof firstField | undefined) =>
        (field?.recent?.effects ?? []).map((effect: { cursor: string }) => effect.cursor);
      expect(cursors(secondField)).toEqual(expect.arrayContaining(cursors(firstField)));
      expect(cursors(secondField).length).toBeGreaterThan(cursors(firstField).length);
    } finally {
      stop();
      stopEvents();
      await embedded.close();
      await hosted.mutation(api.documents.del, { id: created._id });
      await rm(directory, { recursive: true, force: true });
    }
  }, 25_000);

  test("replays one real mutation and returns the exact idempotent settlement", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const mutationId = crypto.randomUUID();
    const request = await pushArgs({
      mutationId,
      functionName: "replay:insertNull",
      args: { slug: mutationId, updatedAt: readTime() },
      inserts: [{ mutationId, ordinal: 0, table: "documents" }],
    });
    const first = await runPush(client, request);
    const retry = await runPush(client, request);
    const freshAttempt = await runPush(client, {
      ...request,
      replayId: crypto.randomUUID(),
      mutationTime: request.mutationTime + 1,
    });
    const requestArgs = request.args as Record<string, unknown>;
    expect(first.outcome).toBe("applied");
    expect(retry).toEqual(first);
    expect(freshAttempt).toEqual(first);
    await expect(
      runPush(client, {
        ...request,
        replayId: crypto.randomUUID(),
        logicalFingerprint: crypto.randomUUID(),
        args: { ...requestArgs, updatedAt: Number(requestArgs.updatedAt) + 1 },
      }),
    ).rejects.toThrow(/different logical mutation or replay attempt/i);
    for (const insert of first.inserts) {
      if (insert.table === "documents") {
        await client.mutation(api.documents.del, { id: insert.id as never });
      }
    }
  });

  test("refreshes a cached applied settlement after its document was deleted", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const mutationId = crypto.randomUUID();
    const request = await pushArgs({
      mutationId,
      functionName: "replay:insertNull",
      args: { slug: mutationId, updatedAt: readTime() },
      inserts: [{ mutationId, ordinal: 0, table: "documents" }],
    });
    const first = await runPush(client, request);
    const document = first.inserts.find((insert) => insert.table === "documents");
    if (!document) throw new Error("Applied insert did not return a document ID.");
    await client.mutation(api.documents.del, { id: document.id as never });

    const replayed = await runPush(client, request);

    expect(replayed.outcome).toBe("applied");
    expect(replayed.authoritative).toContainEqual({
      op: "del",
      table: "documents",
      rowId: document.id,
      plainHash: await hashValue(null),
    });
  });

  test("deduplicates a durable mutation when its envelope retries", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const mutationId = crypto.randomUUID();
    const replicaId = replica();
    const firstRequest = await pushArgs({
      replicaId,
      mutationId,
      functionName: "replay:insertNull",
      args: { slug: mutationId, updatedAt: readTime() },
      inserts: [{ mutationId, ordinal: 0, table: "documents" }],
    });
    const first = await runPush(client, firstRequest);
    const replayed = await runPush(client, firstRequest);

    expect(replayed).toEqual(first);
    expect(replayed.inserts).toEqual(first.inserts);
    await client.mutation(api.embedded.push, {
      request: {
        kind: "progress",
        replicaId,
        consumedSeq: 1n,
        runtime: testRuntime,
      },
    });
    for (const insert of first.inserts) {
      if (insert.table === "documents") {
        await client.mutation(api.documents.del, { id: insert.id as never });
      }
    }
  });

  test("rolls back an arbitrary mutation target that cannot write a settlement", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const slug = `rollback-${crypto.randomUUID()}`;
    const mutationId = crypto.randomUUID();
    const settlement = await runPush(
      client,
      await pushArgs({
        mutationId,
        functionName: "invalid:rawMutationTarget",
        args: { slug },
      }),
    );
    expect(settlement).toMatchObject({
      mutationId,
      outcome: "rejected",
      error: { code: "EMBEDDED_REJECTED" },
      inserts: [],
      authoritative: [],
    });
    expect(await client.query(api.documents.read, { prefix: slug })).toEqual([]);
  });

  test("preserves normal denial and does not disclose authorization-only reads", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const slug = `denied-${crypto.randomUUID()}`;
    const document = await seedDocument({ slug, title: slug });

    const pulled = await openPage(client, {
      functionName: "documents:read",
      args: { prefix: slug },
      runtime: testRuntime,
    });
    const base = pulled.changes.find(
      (change: any) => change.op === "put" && change.rowId === document._id,
    );
    if (!base) throw new Error("Expected the denied document in pull.");
    const rejectedTitle = `rejected-${slug}`;
    const rejectedAt = readTime();
    const mutationId = crypto.randomUUID();
    const rejected = await runPush(
      client,
      await pushArgs({
        mutationId,
        functionName: "auth:deniedUpdate",
        args: { id: document._id, title: rejectedTitle, updatedAt: rejectedAt },
        reads: [
          {
            kind: "point",
            table: "documents",
            rowId: document._id,
            plainHash: await hashDocument(document, documentMergeFields),
            merge: [],
          },
        ],
        afterImages: [
          {
            content: "value",
            table: "documents",
            rowId: document._id,
            value: {
              slug: document.slug,
              updatedAt: rejectedAt,
            },
          },
        ],
      }),
    );
    expect(rejected.outcome).toBe("rejected");
    expect(rejected.revisions).toEqual([]);

    await expect(client.mutation(api.auth.deniedMutation, { slug })).rejects.toThrow();
    await expect(
      openPage(client, {
        functionName: "auth:deniedQuery",
        args: { id: document._id },
        runtime: testRuntime,
      }),
    ).rejects.toThrow();
    expect(await client.query(api.documents.read, { prefix: slug })).toHaveLength(1);
    await client.mutation(api.documents.del, { id: document._id });
  });

  test("removes a row from the complete snapshot after it exits query membership", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const prefix = `membership-${crypto.randomUUID()}`;
    const document = await seedDocument({ title: prefix, slug: prefix });
    expect(document.updatedAt).toBeGreaterThan(0);
    const request = {
      functionName: "documents:read",
      args: { prefix },
      runtime: testRuntime,
    };
    const first = await openPage(client, request);
    expect(first.members).toContainEqual({ rowId: document._id, table: "documents" });
    await client.mutation(api.documents.write, {
      id: document._id,
      slug: `moved-${prefix}`,
    });
    const second = await openPage(client, request);
    expect(second.members).not.toContainEqual({ rowId: document._id, table: "documents" });
    expect(second.changes).not.toContainEqual(
      expect.objectContaining({ rowId: document._id, table: "documents" }),
    );
    await client.mutation(api.documents.del, { id: document._id });
  });

  test("includes an unchanged row when it enters a limited query window", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const prefix = `window-${crypto.randomUUID()}`;
    const older = await seedDocument({
      title: `${prefix}-b-older`,
      slug: `${prefix}-b-older`,
    });
    const newer = await seedDocument({
      title: `${prefix}-a-newer`,
      slug: `${prefix}-a-newer`,
    });
    const request = {
      functionName: "documents:read",
      args: { limit: 1, prefix },
      runtime: testRuntime,
    };
    const first = await openPage(client, request);
    expect(first.members).toEqual([{ rowId: newer._id, table: "documents" }]);

    await client.mutation(api.documents.del, { id: newer._id });
    const second = await openPage(client, request);
    expect(second.members).toEqual([{ rowId: older._id, table: "documents" }]);
    expect(second.changes).toContainEqual(
      expect.objectContaining({ op: "put", rowId: older._id, table: "documents" }),
    );
    await client.mutation(api.documents.del, { id: older._id });
  });

  test("makes retained-query membership transitions self-contained", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const prefix = `window-reentry-${crypto.randomUUID()}`;
    const first = await seedDocument({
      title: `${prefix}-b-first`,
      slug: `${prefix}-b-first`,
    });
    const second = await seedDocument({
      title: `${prefix}-a-second`,
      slug: `${prefix}-a-second`,
    });
    const request = {
      functionName: "documents:read",
      args: { limit: 1, prefix },
      runtime: testRuntime,
    };
    const baseline = await openPage(client, request);
    expect(baseline.members).toEqual([{ rowId: second._id, table: "documents" }]);

    const replacement = await seedDocument({
      title: `${prefix}-0-replacement`,
      slug: `${prefix}-0-replacement`,
    });
    const entered = await openPage(client, request);
    expect(entered.members).toEqual([{ rowId: replacement._id, table: "documents" }]);
    expect(entered.changes).toContainEqual(
      expect.objectContaining({ op: "put", rowId: replacement._id, table: "documents" }),
    );

    await client.mutation(api.documents.del, { id: replacement._id });
    const reentered = await openPage(client, request);
    expect(reentered.members).toEqual([{ rowId: second._id, table: "documents" }]);
    expect(reentered.changes).toContainEqual(
      expect.objectContaining({ op: "put", rowId: second._id, table: "documents" }),
    );

    await Promise.all(
      [first._id, second._id].map((id) => client.mutation(api.documents.del, { id })),
    );
  });

  test("rolls back a replay when a plain point witness moved", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const prefix = `conflict-${crypto.randomUUID()}`;
    const document = await seedDocument({ title: prefix, slug: prefix });
    const pulled = await openPage(client, {
      functionName: "documents:read",
      args: { prefix },
      runtime: testRuntime,
    });
    const base = pulled.changes.find(
      (change: any) => change.op === "put" && change.rowId === document._id,
    );
    if (!base) throw new Error("Expected the created document in pull.");
    const hostedUpdatedAt = readTime() + 1_000;
    await client.mutation(api.documents.write, {
      id: document._id,
      updatedAt: hostedUpdatedAt,
    });

    const mutationId = crypto.randomUUID();
    const localUpdatedAt = hostedUpdatedAt + 1_000;
    const request = await pushArgs({
      mutationId,
      functionName: "documents:write",
      args: { id: document._id, updatedAt: localUpdatedAt },
      reads: [
        {
          kind: "point",
          table: "documents",
          rowId: document._id,
          plainHash: await hashDocument(document, documentMergeFields),
          merge: [],
        },
      ],
      afterImages: [
        {
          content: "value",
          table: "documents",
          rowId: document._id,
          value: {
            slug: document.slug,
            updatedAt: localUpdatedAt,
          },
        },
      ],
    });
    const settlement = await runPush(client, request);
    expect(settlement.outcome).toBe("conflict");
    expect(settlement.revisions).toHaveLength(1);
    expect(settlement.revisions[0]).toMatchObject({
      table: "documents",
      rowId: document._id,
    });
    const retry = await runPush(client, request);
    expect(retry.revisions).toEqual(settlement.revisions);
    expect(
      (
        await client.query(api.rev.list, {
          where: { id: document._id },
          paginationOpts: { cursor: null, numItems: 64 },
        })
      ).page,
    ).toHaveLength(1);
    expect((await client.query(api.documents.read, { id: document._id }))[0]?.updatedAt).toBe(
      hostedUpdatedAt,
    );
    await client.mutation(api.documents.del, { id: document._id });
  });

  test("does not retain an equal after-image merely because its witness moved", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const prefix = `equal-conflict-${crypto.randomUUID()}`;
    const document = await seedDocument({ title: prefix, slug: prefix });
    const updatedAt = readTime() + 1_000;
    try {
      await client.mutation(api.documents.write, { id: document._id, updatedAt });
      const settlement = await runPush(
        client,
        await pushArgs({
          mutationId: crypto.randomUUID(),
          functionName: "documents:write",
          args: { id: document._id, updatedAt },
          reads: [
            {
              kind: "point",
              table: "documents",
              rowId: document._id,
              plainHash: await hashDocument(document, documentMergeFields),
              merge: [],
            },
          ],
          afterImages: [
            {
              content: "value",
              table: "documents",
              rowId: document._id,
              value: { slug: document.slug, updatedAt },
            },
          ],
        }),
      );

      expect(settlement.outcome).toBe("conflict");
      expect(settlement.revisions).toEqual([]);
      expect(
        (
          await client.query(api.rev.list, {
            where: { id: document._id },
            paginationOpts: { cursor: null, numItems: 64 },
          })
        ).page,
      ).toEqual([]);
    } finally {
      await client.mutation(api.documents.del, { id: document._id });
    }
  });

  test("shares only verified conflicting after-images from a failed grouped write", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const prefix = `group-${crypto.randomUUID()}`;
    const first = await seedDocument({
      slug: `${prefix}-one`,
      title: `${prefix}-one`,
      updatedAt: 1,
    });
    const second = await seedDocument({
      slug: `${prefix}-two`,
      title: `${prefix}-two`,
      updatedAt: 1,
    });
    try {
      const hostedSlug = `${prefix}-hosted`;
      await client.mutation(api.documents.write, { id: first._id, slug: hostedSlug });
      const firstSlug = `${prefix}-local-one`;
      const secondSlug = `${prefix}-local-two`;
      const updatedAt = 3;
      const mutationId = crypto.randomUUID();
      const settlement = await runPush(
        client,
        await pushArgs({
          mutationId,
          functionName: "replay:updatePair",
          args: {
            first: first._id,
            second: second._id,
            firstSlug,
            secondSlug,
            updatedAt,
          },
          reads: [
            {
              kind: "point",
              table: "documents",
              rowId: first._id,
              plainHash: await hashDocument(first, documentMergeFields),
              merge: [],
            },
            {
              kind: "point",
              table: "documents",
              rowId: second._id,
              plainHash: await hashDocument(second, documentMergeFields),
              merge: [],
            },
          ],
          afterImages: [
            {
              content: "value",
              table: "documents",
              rowId: first._id,
              value: {
                slug: firstSlug,
                updatedAt,
              },
            },
            {
              content: "value",
              table: "documents",
              rowId: second._id,
              value: {
                slug: secondSlug,
                updatedAt,
              },
            },
          ],
        }),
      );
      expect(settlement.outcome).toBe("conflict");
      expect(settlement.revisions).toHaveLength(2);
      expect(settlement.revisions).toEqual(
        expect.arrayContaining([
          expect.objectContaining({ table: "documents", rowId: first._id }),
          expect.objectContaining({ table: "documents", rowId: second._id }),
        ]),
      );
      expect((await client.query(api.documents.read, { id: first._id }))[0]?.slug).toBe(hostedSlug);
      expect((await client.query(api.documents.read, { id: second._id }))[0]?.slug).toBe(
        second.slug,
      );
    } finally {
      await Promise.all([
        client.mutation(api.documents.del, { id: first._id }),
        client.mutation(api.documents.del, { id: second._id }),
      ]);
    }
  });

  test("never lets an unrelated wire witness choose correction or revision rows", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const prefix = `witness-boundary-${crypto.randomUUID()}`;
    const changed = await seedDocument({
      slug: `${prefix}-changed`,
      title: `${prefix}-changed`,
      updatedAt: 1,
    });
    const unrelated = await seedDocument({
      slug: `${prefix}-unrelated`,
      title: `${prefix}-unrelated`,
      updatedAt: 1,
    });
    try {
      await client.mutation(api.documents.write, { id: unrelated._id, updatedAt: 2 });
      const settlement = await runPush(
        client,
        await pushArgs({
          mutationId: crypto.randomUUID(),
          functionName: "documents:write",
          args: { id: changed._id, updatedAt: 3 },
          reads: [
            {
              kind: "point",
              table: "documents",
              rowId: unrelated._id,
              plainHash: await hashDocument(unrelated, documentMergeFields),
              merge: [],
            },
          ],
          afterImages: [
            {
              content: "value",
              table: "documents",
              rowId: changed._id,
              value: {
                slug: changed.slug,
                updatedAt: 3,
              },
            },
            {
              content: "value",
              table: "documents",
              rowId: unrelated._id,
              value: {
                slug: unrelated.slug,
                updatedAt: unrelated.updatedAt,
              },
            },
          ],
        }),
      );

      expect(settlement.outcome).toBe("conflict");
      expect(settlement.authoritative).toEqual([
        expect.objectContaining({ rowId: changed._id, table: "documents" }),
      ]);
      expect(settlement.revisions).toEqual([
        expect.objectContaining({ rowId: changed._id, table: "documents" }),
      ]);
      expect(
        (
          await client.query(api.rev.list, {
            where: { id: unrelated._id },
            paginationOpts: { cursor: null, numItems: 64 },
          })
        ).page,
      ).toEqual([]);
    } finally {
      await Promise.all([
        client.mutation(api.documents.del, { id: changed._id }),
        client.mutation(api.documents.del, { id: unrelated._id }),
      ]);
    }
  });

  test("exposes canonical rev facade paging, restore, active protection, and removal", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const title = `rev-${crypto.randomUUID()}`;
    const document = await seedDocument({ slug: title, title });
    const directory = await Promise.resolve(Scratch.directory("embedded-rev-"));
    const device = await openRemoteClient(directory);
    const stopWatch = device.watch(api.documents.read, { prefix: title }).onUpdate(() => undefined);
    try {
      const first = await client.mutation(api.rev.create, { id: document._id });
      const local = await waitForLocalDocument(device, title, "revision document on the device");
      await device.mutation(api.documents.write, {
        id: local._id,
        splices: [{ index: title.length, delete: 0, insert: "-two" }],
      });
      await waitForHostedTitle(client, document._id, `${title}-two`);
      const second = await client.mutation(api.rev.create, { id: document._id });

      await expect(
        client.query(api.rev.get, { id: document._id, revId: first.revId }),
      ).resolves.toMatchObject({
        revId: first.revId,
      });

      const firstPage = await client.query(api.rev.list, {
        where: { id: document._id },
        paginationOpts: { cursor: null, numItems: 1 },
      });
      expect(firstPage).toMatchObject({ isDone: false, page: [{ revId: second.revId }] });
      const secondPage = await client.query(api.rev.list, {
        where: { id: document._id },
        paginationOpts: { cursor: firstPage.continueCursor, numItems: 1 },
      });
      expect(secondPage).toMatchObject({ page: [{ revId: first.revId }] });
      if (!secondPage.isDone) {
        await expect(
          client.query(api.rev.list, {
            where: { id: document._id },
            paginationOpts: { cursor: secondPage.continueCursor, numItems: 1 },
          }),
        ).resolves.toMatchObject({ isDone: true, page: [] });
      }

      expect(
        await client.mutation(api.rev.restore, { id: document._id, revId: first.revId }),
      ).toMatchObject({ revId: first.revId, status: "active" });
      expect((await client.query(api.documents.read, { id: document._id }))[0]?.title).toBe(title);
      expect(
        (
          await client.query(api.rev.list, {
            where: { id: document._id },
            paginationOpts: {
              cursor: null,
              numItems: 10,
              maximumRowsRead: 10,
              maximumBytesRead: 1024 * 1024,
            },
          })
        ).page.flatMap((rev) => (rev.status === "retained" ? [rev.revId] : [])),
      ).toEqual([second.revId]);
      await expect(
        client.mutation(api.rev.remove, {
          id: document._id,
          revId: first.revId,
          numItems: 1,
        }),
      ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });

      expect(
        await client.mutation(api.rev.restore, { id: document._id, revId: second.revId }),
      ).toMatchObject({ revId: second.revId, status: "active" });
      expect((await client.query(api.documents.read, { id: document._id }))[0]?.title).toBe(
        `${title}-two`,
      );
      let removal = await client.mutation(api.rev.remove, {
        id: document._id,
        revId: first.revId,
        numItems: 1,
      });
      expect(removal.deleted).toBeGreaterThanOrEqual(1);
      for (let calls = 0; !removal.isDone && calls < 16; calls += 1) {
        removal = await client.mutation(api.rev.remove, {
          id: document._id,
          revId: first.revId,
          numItems: 1,
        });
        expect(removal.deleted).toBeLessThanOrEqual(1);
      }
      expect(removal.isDone).toBe(true);
      // Each restore kept the version it displaced; only `second` was kept any other way.
      const kept = (
        await client.query(api.rev.list, {
          where: { id: document._id },
          paginationOpts: { cursor: null, numItems: 10 },
        })
      ).page;
      expect(kept.map((revision) => revision.revId)).toContain(second.revId);
      expect(kept.map((revision) => revision.revId)).not.toContain(first.revId);
      expect(
        kept.filter((revision) => revision.revId !== second.revId).map(({ origin }) => origin),
      ).toEqual(kept.filter((revision) => revision.revId !== second.revId).map(() => "displaced"));
    } finally {
      stopWatch();
      await device.close();
      await rm(directory, { recursive: true, force: true });
      await client.mutation(api.documents.del, { id: document._id });
    }
  });

  test("reproduces a bounded index range and conflicts when its contents move", async () => {
    const client = new ConvexHttpClient(remoteUrl);
    const prefix = `range-${crypto.randomUUID()}`;
    const document = await seedDocument({
      title: prefix,
      slug: prefix,
      updatedAt: readTime(),
    });
    // The newest row is the one just seeded: the shared deployment keeps rows earlier runs left,
    // under whatever frame format was current then, and the range must read only what this test
    // wrote. The hosted write below moves the row, so the range's contents move whatever else lands.
    const rows = await client.query(api.documents.read, { limit: 1 });
    const membersHash = await hashValue(
      await Promise.all(
        rows.map(async (row: Record<string, unknown> & { _id: string }) => ({
          id: row._id,
          hash: await hashDocument(row, documentMergeFields),
        })),
      ),
    );
    const hostedUpdatedAt = document.updatedAt + 1_000;
    await client.mutation(api.documents.write, {
      id: document._id,
      updatedAt: hostedUpdatedAt,
    });

    const mutationId = crypto.randomUUID();
    const settlement = await runPush(
      client,
      await pushArgs({
        mutationId,
        functionName: "documents:write",
        args: { id: document._id, updatedAt: hostedUpdatedAt + 1_000 },
        reads: [
          {
            kind: "range",
            table: "documents",
            index: "by_updatedAt",
            equality: [],
            limit: 1,
            order: "desc",
            membersHash,
          },
        ],
      }),
    );
    expect(settlement.outcome).toBe("conflict");
    expect((await client.query(api.documents.read, { id: document._id }))[0]?.updatedAt).toBe(
      hostedUpdatedAt,
    );
    await client.mutation(api.documents.del, { id: document._id });
  });
});
