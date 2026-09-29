import { rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { Scratch } from "../testkit/scratch";

import { ConvexHttpClient } from "convex/browser";
import type { Id } from "../fixture/convex/_generated/dataModel";
import { expect, test } from "vitest";

import { api } from "../fixture/convex/_generated/api";
import * as documents from "../fixture/convex/documents";
import schema from "../../../../demos/app/convex/schema";
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";
import { fixtureRemoteUrl } from "../testkit/remote";
import { waitUntil } from "../testkit/runtime";
import { read as readTime } from "../testkit/time";
import {
  authorEditorTransaction,
  editorTransactionBlocks,
  initializeEditor,
  readEditor,
  type EditorField,
  type EditorProjection,
} from "../../../../demos/browser/vite/src/lib/editor";
import { Script } from "../../../../demos/browser/vite/src/lib/script";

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

function text(document: Awaited<ReturnType<typeof readEditor>>["document"]): string {
  const content = document[0]?.content;
  if (!Array.isArray(content)) return "";
  return content
    .map((part) =>
      part.type === "link" ? part.content.map(({ text }) => text).join("") : part.text,
    )
    .join("");
}

async function readBody(field: EditorField) {
  return await waitUntil(
    async () => {
      try {
        return await readEditor(field);
      } catch {
        return undefined;
      }
    },
    (value) => value !== undefined && value.state.tree !== null,
    "materialized editor body",
    15_000,
  );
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

    const leftField: EditorField = await left.doc<{ id: Id<"documents"> }, EditorProjection>({
      args: { id: leftDocument._id },
      query: api.documents.body,
    });
    const rightField: EditorField = await right.doc<{ id: Id<"documents"> }, EditorProjection>({
      args: { id: rightDocument._id },
      query: api.documents.body,
    });
    const edit = (client: ConvexEmbeddedClient, id: Id<"documents">, script: Script) =>
      client.mutation(api.documents.editBody, { id, edits: script.edits });
    try {
      const leftEditor = BlockNoteEditor.create({ initialContent: initial });
      const initialized = new Script();
      initializeEditor(initialized, leftEditor.document);
      await edit(left, leftDocument._id, initialized);
      await leftField.flush();
      const rightBody = await readBody(rightField);
      if (!rightBody) throw new Error("Missing initial editor body on the second client");
      const leftBody = await readBody(leftField);
      if (!leftBody) throw new Error("Missing initial editor body on the first client");
      const leftState = leftBody.state;
      const rightState = rightBody.state;
      const rightEditor = BlockNoteEditor.create({ initialContent: initial });
      const leftTransaction = leftEditor.prosemirrorState.tr.insertText("L", 3);
      const rightTransaction = rightEditor.prosemirrorState.tr.insertText("R", 3);
      const [leftBefore, leftAfter] = editorTransactionBlocks(leftTransaction);
      const [rightBefore, rightAfter] = editorTransactionBlocks(rightTransaction);

      const leftScript = new Script();
      authorEditorTransaction(leftScript, leftState, leftTransaction, leftBefore, leftAfter);
      const rightScript = new Script();
      authorEditorTransaction(rightScript, rightState, rightTransaction, rightBefore, rightAfter);
      await Promise.all([
        edit(left, leftDocument._id, leftScript),
        edit(right, rightDocument._id, rightScript),
      ]);
      await Promise.all([leftField.flush(), rightField.flush()]);

      const settled = await waitUntil(
        async () => {
          const [leftBody, rightBody] = await Promise.all([
            readBody(leftField),
            readBody(rightField),
          ]);
          if (!leftBody || !rightBody) return { left: "", right: "" };
          return { left: text(leftBody.document), right: text(rightBody.document) };
        },
        (value) =>
          value.left === value.right && value.left.includes("L") && value.left.includes("R"),
        "converged BlockNote body",
        15_000,
      );
      expect(settled.left).toContain("L");
      expect(settled.left).toContain("R");
    } finally {
      await Promise.all([leftField.close(), rightField.close()]);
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
