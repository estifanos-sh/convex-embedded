import { rm } from "node:fs/promises";
import { join } from "node:path";
import { Scratch } from "../testkit/scratch";

import { ConvexHttpClient } from "convex/browser";
import type { Value } from "convex/values";
import type { DocHandle } from "@estifanos-sh/convex-embedded/node";
import type { Id } from "../fixture/convex/_generated/dataModel";
import { expect, test } from "vitest";

import { api } from "../fixture/convex/_generated/api";
import * as documents from "../fixture/convex/documents";
import schema from "../../../../demos/app/convex/schema";
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";
import { fixtureRemoteUrl } from "../testkit/remote";
import { waitUntil } from "../testkit/runtime";
import { read as readTime } from "../testkit/time";

const remoteUrl = fixtureRemoteUrl();

async function openClient(directory: string, online = true): Promise<ConvexEmbeddedClient> {
  const client = new ConvexEmbeddedClient({
    modules: { documents },
    path: join(directory, "embedded.sqlite3"),
    schema,
    ...(online ? { url: remoteUrl } : {}),
  });
  await client.open();
  return client;
}

type Settled = Readonly<Record<string, unknown>>;

/**
 * A stale requirement, as a device authors one: the left device observes the key absent, goes
 * offline, and while it is away the right device assigns the key and the deployment admits it.
 * Offline, the left device's requirement still holds against everything it has, so its edit
 * commits there; once it is back online the deployment refuses it. `edit` runs on the offline
 * left device and answers what the test keeps of it.
 */
async function stale<T>(
  prefix: string,
  edit: (
    client: ConvexEmbeddedClient,
    id: Id<"documents">,
    absent: unknown,
    field: DocHandle<Record<string, Value>>,
  ) => Promise<T>,
  check: (
    fields: readonly DocHandle<Record<string, Value>>[],
    rejections: () => Settled[],
    kept: T,
  ) => Promise<void>,
): Promise<void> {
  const hosted = new ConvexHttpClient(remoteUrl);
  const slug = `${prefix}-${crypto.randomUUID()}`;
  const [leftDirectory, rightDirectory] = await Promise.all([
    Promise.resolve(Scratch.directory("embedded-requirement-left-")),
    Promise.resolve(Scratch.directory("embedded-requirement-right-")),
  ]);
  const opened: ConvexEmbeddedClient[] = [];
  const watches: (() => void)[] = [];
  // A device replicates the rows a query of its watches: the document, on both devices.
  const open = async (directory: string, online = true) => {
    const client = await openClient(directory, online);
    opened.push(client);
    if (online)
      watches.push(client.watch(api.documents.read, { prefix: slug }).onUpdate(() => undefined));
    return client;
  };
  const field = (client: ConvexEmbeddedClient, id: Id<"documents">) =>
    client.doc<{ id: Id<"documents"> }, Record<string, Value>>({
      args: { id },
      query: api.documents.body,
    });
  const row = async (client: ConvexEmbeddedClient) => {
    const found = await waitUntil(
      () => client.query(api.documents.read, { slug }).then((rows) => rows[0]),
      (value) => value !== undefined,
      "replicated document",
      15_000,
    );
    if (!found) throw new Error("Missing replicated document");
    return found._id;
  };
  try {
    let left = await open(leftDirectory);
    const right = await open(rightDirectory);
    await left.mutation(api.documents.write, { slug, title: "requirement", updatedAt: readTime() });
    const [id, rightId] = await Promise.all([row(left), row(right)]);
    const leftField = await field(left, id);
    const absent = await leftField.observation.get({ map: null, key: "k" });
    expect(absent.operationId).toBeNull();
    await leftField.close();
    await left.close();

    const rightField = await field(right, rightId);
    await right.mutation(api.documents.assign, { id: rightId, key: "k", value: "right" });
    await waitUntil(
      async () => rightField.status.get().draft,
      (draft) => !draft,
      "the right device's key admitted",
      15_000,
    );

    left = await open(leftDirectory, false);
    const leftId = await row(left);
    const offlineField = await field(left, leftId);
    const kept = await edit(left, leftId, absent, offlineField);
    await offlineField.close();
    await left.close();

    left = await open(leftDirectory);
    const outcomes: Settled[] = [];
    const stop = left.trace.subscribe((span) => {
      if (span.name !== "remote.tick" || span.end === undefined) return;
      for (const event of span.events)
        if (event.name === "settled") outcomes.push(event.attributes ?? {});
    });
    const fields = [await field(left, await row(left)), rightField];
    try {
      await check(fields, () => outcomes.filter((outcome) => outcome.outcome === "rejected"), kept);
    } finally {
      stop();
      await Promise.all(fields.map((opened) => opened.close()));
    }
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
}

test("a refused requirement publishes nothing and every device converges without it", async () => {
  await stale(
    "requirement",
    async (client, id, absent) => {
      await client.mutation(api.documents.assign, {
        id,
        key: "k2",
        value: "left",
        require: absent,
      });
    },
    async (fields, rejections) => {
      const settled = await waitUntil(
        async () =>
          await Promise.all(
            fields.map(async (field) => ({
              k: (await field.root.get({ key: "k" }))?.value,
              k2: (await field.root.get({ key: "k2" }))?.value,
              draft: field.status.get().draft,
            })),
          ),
        (views) =>
          views.every((view) => view.k === "right" && view.k2 === undefined && !view.draft),
        "both clients converged without the refused group",
        20_000,
      );
      expect(settled).toEqual([
        { k: "right", k2: undefined, draft: false },
        { k: "right", k2: undefined, draft: false },
      ]);
      expect(rejections()).toMatchObject([
        { outcome: "rejected", code: "EMBEDDED_INADMISSIBLE", refusal: "requirementNotHeld" },
      ]);
    },
  );
}, 70_000);

test("a rejected group's contributions leave every listing on every device", async () => {
  const listing = (field: DocHandle<Record<string, Value>>) =>
    field.root.operation.list({ key: "k", paginationOpts: { numItems: 64, cursor: null } });
  await stale(
    "rejected-listing",
    async (client, id, absent, field) => {
      const refused = await client.mutation(api.documents.assign, {
        id,
        key: "k",
        value: "left",
        require: absent,
      });
      const pending = await listing(field);
      expect(pending.page.map((entry) => entry.operationId.key)).toContain(refused.key);
      return refused.key;
    },
    async (fields, rejections, refused) => {
      const settled = await waitUntil(
        async () =>
          await Promise.all(
            fields.map(async (field) => {
              const page = await listing(field);
              return {
                total: page.total,
                operations: page.page.map((entry) => entry.operationId.key),
                dispositions: page.page.map((entry) => entry.disposition),
                draft: field.status.get().draft,
              };
            }),
          ),
        (views) => views.every((view) => view.total === 1n && !view.draft),
        "both clients list the key without the rejected group",
        20_000,
      );
      for (const view of settled) {
        expect(view.operations).not.toContain(refused);
        expect(view.dispositions).toEqual(["current"]);
      }
      expect(rejections()).toMatchObject([
        { outcome: "rejected", code: "EMBEDDED_INADMISSIBLE", refusal: "requirementNotHeld" },
      ]);
    },
  );
}, 70_000);
