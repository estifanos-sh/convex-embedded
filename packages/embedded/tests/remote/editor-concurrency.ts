import { rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { Scratch } from "../testkit/scratch";

import { ConvexHttpClient } from "convex/browser";
import { expect, test } from "vitest";

import { api } from "../fixture/convex/_generated/api";
import * as documents from "../fixture/convex/documents";
import schema from "../../../../demos/app/convex/schema";
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";
import { fixtureRemoteUrl } from "../testkit/remote";
import { waitUntil } from "../testkit/runtime";
import { read as readTime } from "../testkit/time";
import { Body } from "../../../../demos/browser/vite/src/lib/body";

const remoteUrl = fixtureRemoteUrl();
const initial = [{ id: "p", type: "paragraph" as const, content: "seed" }];

const demoRequire = createRequire(
  new URL("../../../../demos/browser/vite/package.json", import.meta.url),
);
const { BlockNoteEditor } = await import(
  demoRequire.resolve("@blocknote/core").replace(/\.cjs$/, ".js")
);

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

function text(document: readonly { content?: unknown }[]): string {
  const content = document[0]?.content;
  if (!Array.isArray(content)) return "";
  return content
    .map((part: { type: string; text?: string; content?: { text: string }[] }) =>
      part.type === "link"
        ? (part.content ?? []).map(({ text }) => text).join("")
        : (part.text ?? ""),
    )
    .join("");
}

test("two clients preserve concurrent BlockNote text edits after hosted settlement", async () => {
  const hosted = new ConvexHttpClient(remoteUrl);
  const slug = `editor-concurrency-${crypto.randomUUID()}`;
  const directories = await Promise.all([
    Promise.resolve(Scratch.directory("embedded-editor-left-")),
    Promise.resolve(Scratch.directory("embedded-editor-right-")),
  ]);
  const [left, right] = await Promise.all(directories.map(openRemoteClient));
  const watches = [left, right].map((client) =>
    client.watch(api.documents.read, { prefix: slug }).onUpdate(() => undefined),
  );
  try {
    await left.mutation(api.documents.write, {
      slug,
      title: "editor concurrency",
      updatedAt: readTime(),
    });
    const [leftDocument, rightDocument] = await Promise.all(
      [left, right].map((client) =>
        waitUntil(
          () => client.query(api.documents.read, { slug }).then((rows) => rows[0]),
          (value) => value !== undefined,
          "replicated editor document",
          15_000,
        ),
      ),
    );
    if (!leftDocument || !rightDocument) throw new Error("Missing replicated editor document");

    // Each client binds its own editor to the body: blocks are rows, their order a list of ids.
    const leftEditor = BlockNoteEditor.create({ initialContent: initial });
    const leftBody = new Body(left, leftEditor, leftDocument._id);
    leftBody.open();
    await leftBody.ready;
    leftEditor.replaceBlocks(leftEditor.document, initial);
    for (let round = 0; round < 3; round += 1) await leftBody.flush();
    const rightEditor = BlockNoteEditor.create({ initialContent: [{ type: "paragraph" }] });
    const rightBody = new Body(right, rightEditor, rightDocument._id);
    rightBody.open();
    try {
      await waitUntil(
        async () => text(rightEditor.document),
        (value) => value === "seed",
        "seeded body on the second client",
        15_000,
      );
      // Both type into the one block at once: the engine merges the two writes.
      leftEditor.updateBlock(leftEditor.document[0]!, { content: "seLed" });
      rightEditor.updateBlock(rightEditor.document[0]!, { content: "seeRd" });
      await Promise.all([leftBody.flush(), rightBody.flush()]);
      const settled = await waitUntil(
        async () => ({ left: text(leftEditor.document), right: text(rightEditor.document) }),
        (value) =>
          value.left === value.right && value.left.includes("L") && value.left.includes("R"),
        "converged BlockNote body",
        15_000,
      );
      expect(settled.left).toContain("L");
      expect(settled.left).toContain("R");
    } finally {
      await Promise.all([leftBody.close(), rightBody.close()]);
    }
  } finally {
    for (const stop of watches) stop();
    await Promise.all([left.close(), right.close()]);
    const seeded = (await hosted.query(api.documents.read, { slug }))[0];
    if (seeded) await hosted.mutation(api.documents.del, { id: seeded._id });
    await Promise.all(
      directories.map((directory) => rm(directory, { recursive: true, force: true })),
    );
  }
}, 70_000);
