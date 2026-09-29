import { rm } from "node:fs/promises";
import { join } from "node:path";
import { Scratch } from "../testkit/scratch";

import { ConvexHttpClient } from "convex/browser";
import type { Value } from "convex/values";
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

async function openRemoteClient(directory: string): Promise<ConvexEmbeddedClient> {
  const client = new ConvexEmbeddedClient({
    modules: { documents },
    path: join(directory, "embedded.sqlite3"),
    schema,
    url: remoteUrl,
  });
  await client.open();
  return client;
}

test("a refused requirement publishes nothing and every device converges without it", async () => {
  const hosted = new ConvexHttpClient(remoteUrl);
  const slug = `requirement-${crypto.randomUUID()}`;
  const directories = await Promise.all([
    Promise.resolve(Scratch.directory("embedded-requirement-left-")),
    Promise.resolve(Scratch.directory("embedded-requirement-right-")),
  ]);
  const [left, right] = await Promise.all(directories.map(openRemoteClient));
  const outcomes: Array<Readonly<Record<string, unknown>>> = [];
  const stop = left.trace.subscribe((span) => {
    if (span.name !== "remote.tick" || span.end === undefined) return;
    for (const event of span.events)
      if (event.name === "settled") outcomes.push(event.attributes ?? {});
  });
  const rejections = () => outcomes.filter((outcome) => outcome.outcome === "rejected");
  const watches = [left, right].map((client) =>
    client.watch(api.documents.read, { prefix: slug }).onUpdate(() => undefined),
  );
  try {
    await left.mutation(api.documents.write, {
      slug,
      title: "requirement",
      updatedAt: readTime(),
    });
    const fields = await Promise.all(
      [left, right].map(async (client) => {
        const row = await waitUntil(
          () => client.query(api.documents.read, { slug }).then((rows) => rows[0]),
          (value) => value !== undefined,
          "replicated document",
          15_000,
        );
        if (!row) throw new Error("Missing replicated document");
        const field = await client.doc<{ id: Id<"documents"> }, Record<string, Value>>({
          args: { id: row._id },
          query: api.documents.body,
        });
        return { client, id: row._id, field };
      }),
    );
    const [leftOpened, rightOpened] = fields;
    if (!leftOpened || !rightOpened) throw new Error("Missing fields");
    const leftField = leftOpened.field;
    const rightField = rightOpened.field;
    const assign = (opened: typeof leftOpened, key: string, value: string, require?: unknown) =>
      opened.client.mutation(api.documents.assign, {
        id: opened.id,
        key,
        value,
        ...(require === undefined ? {} : { require }),
      });
    try {
      const absent = await leftField.observation.get({ map: null, key: "k" });
      expect(absent.operationId).toBeNull();

      await assign(rightOpened, "k", "right");
      await rightField.flush();
      await waitUntil(
        () => leftField.root.get({ key: "k" }),
        (entry) => entry !== null,
        "the right client's key on the left client",
        15_000,
      );

      await assign(leftOpened, "k2", "left", absent).catch(() => undefined);
      await leftField.flush().catch(() => undefined);

      const settled = await waitUntil(
        async () =>
          await Promise.all(
            [leftField, rightField].map(async (field) => ({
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
    } finally {
      await Promise.all([leftField.close(), rightField.close()]);
    }
  } finally {
    stop();
    for (const stop of watches) stop();
    await Promise.all([left.close(), right.close()]);
    const seeded = (await hosted.query(api.documents.read, { slug }))[0];
    if (seeded) await hosted.mutation(api.documents.del, { id: seeded._id });
    await Promise.all(
      directories.map((directory) => rm(directory, { recursive: true, force: true })),
    );
  }
}, 70_000);

test("a rejected group's contributions leave every listing on every device", async () => {
  const hosted = new ConvexHttpClient(remoteUrl);
  const slug = `rejected-listing-${crypto.randomUUID()}`;
  const directories = await Promise.all([
    Promise.resolve(Scratch.directory("embedded-requirement-left-")),
    Promise.resolve(Scratch.directory("embedded-requirement-right-")),
  ]);
  const [left, right] = await Promise.all(directories.map(openRemoteClient));
  const outcomes: Array<Readonly<Record<string, unknown>>> = [];
  const stop = left.trace.subscribe((span) => {
    if (span.name !== "remote.tick" || span.end === undefined) return;
    for (const event of span.events)
      if (event.name === "settled") outcomes.push(event.attributes ?? {});
  });
  const rejections = () => outcomes.filter((outcome) => outcome.outcome === "rejected");
  const watches = [left, right].map((client) =>
    client.watch(api.documents.read, { prefix: slug }).onUpdate(() => undefined),
  );
  try {
    await left.mutation(api.documents.write, {
      slug,
      title: "requirement",
      updatedAt: readTime(),
    });
    const fields = await Promise.all(
      [left, right].map(async (client) => {
        const row = await waitUntil(
          () => client.query(api.documents.read, { slug }).then((rows) => rows[0]),
          (value) => value !== undefined,
          "replicated document",
          15_000,
        );
        if (!row) throw new Error("Missing replicated document");
        const field = await client.doc<{ id: Id<"documents"> }, Record<string, Value>>({
          args: { id: row._id },
          query: api.documents.body,
        });
        return { client, id: row._id, field };
      }),
    );
    const [leftOpened, rightOpened] = fields;
    if (!leftOpened || !rightOpened) throw new Error("Missing fields");
    const leftField = leftOpened.field;
    const rightField = rightOpened.field;
    const assign = (opened: typeof leftOpened, key: string, value: string, require?: unknown) =>
      opened.client.mutation(api.documents.assign, {
        id: opened.id,
        key,
        value,
        ...(require === undefined ? {} : { require }),
      });
    try {
      const absent = await leftField.observation.get({ map: null, key: "k" });
      expect(absent.operationId).toBeNull();

      await assign(rightOpened, "k", "right");
      await rightField.flush();
      await waitUntil(
        () => leftField.root.get({ key: "k" }),
        (entry) => entry !== null,
        "the right client's key on the left client",
        15_000,
      );

      const listing = (field: typeof leftField) =>
        field.root.operation.list({ key: "k", paginationOpts: { numItems: 64, cursor: null } });
      const refused = await assign(leftOpened, "k", "left", absent);
      const pending = await listing(leftField);
      expect(pending.page.map((entry) => entry.operationId.key)).toContain(refused.key);
      await leftField.flush().catch(() => undefined);

      const settled = await waitUntil(
        async () =>
          await Promise.all(
            [leftField, rightField].map(async (field) => {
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
        expect(view.operations).not.toContain(refused.key);
        expect(view.dispositions).toEqual(["current"]);
      }
      expect(rejections()).toMatchObject([
        { outcome: "rejected", code: "EMBEDDED_INADMISSIBLE", refusal: "requirementNotHeld" },
      ]);
    } finally {
      await Promise.all([leftField.close(), rightField.close()]);
    }
  } finally {
    stop();
    for (const stop of watches) stop();
    await Promise.all([left.close(), right.close()]);
    const seeded = (await hosted.query(api.documents.read, { slug }))[0];
    if (seeded) await hosted.mutation(api.documents.del, { id: seeded._id });
    await Promise.all(
      directories.map((directory) => rm(directory, { recursive: true, force: true })),
    );
  }
}, 70_000);
