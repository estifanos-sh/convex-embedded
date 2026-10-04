import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { BlockNoteEditor, type Block, type PartialBlock } from "@blocknote/core";
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";
import { afterAll, afterEach, beforeAll, expect, test, vi } from "vitest";

import { api } from "../../../app/convex/_generated/api";
import type { Id } from "../../../app/convex/_generated/dataModel";
import * as documents from "../../../app/convex/documents";
import schema from "../../../app/convex/schema";
import { writesOf } from "../src/lib/blocks";
import { Body } from "../src/lib/body";

let directory: string;
let client: ConvexEmbeddedClient;

beforeAll(async () => {
  directory = mkdtempSync(join(tmpdir(), "convex-embedded-body-"));
  client = new ConvexEmbeddedClient({
    modules: { documents: documents as unknown as Record<string, unknown> },
    path: join(directory, "body.sqlite3"),
    schema,
  });
  await client.open();
}, 120_000);

afterEach(() => {
  vi.useRealTimers();
});

afterAll(async () => {
  await client?.close();
  rmSync(directory, { force: true, recursive: true });
});

const word = gs
  .arrays(gs.sampledFrom(["a", "b", " ", "é", "😀"]), { minSize: 1, maxSize: 4 })
  .map((scalars: string[]) => scalars.join(""));

type Inline = Exclude<NonNullable<PartialBlock["content"]>, { type: "tableContent" }>;

/** A styled run, as BlockNote's inline content writes one. */
function drawInline(tc: hegel.TestCase): Inline {
  return Array.from({ length: tc.draw(gs.integers({ minValue: 1, maxValue: 3 })) }, () => {
    const styles = {
      ...(tc.draw(gs.booleans()) ? { bold: true } : {}),
      ...(tc.draw(gs.booleans()) ? { italic: true } : {}),
    };
    const run = { type: "text", text: tc.draw(word), styles };
    return tc.draw(gs.booleans())
      ? run
      : {
          type: "link",
          href: `https://${tc.draw(gs.sampledFrom(["a", "b"]))}.test`,
          content: [run],
        };
  }) as Inline;
}

/** An editor's document spelled without its ids: what two editors of one body must agree on. */
function spelled(blocks: readonly Block[]): unknown {
  const strip = (writes: ReturnType<typeof writesOf>): unknown[] =>
    writes.map(({ id: _id, key: _key, children, ...block }) => ({
      ...block,
      children: strip(children),
    }));
  return strip(writesOf(blocks, (id) => id));
}

/** One turn of the event loop, in which the store's own work lands. */
const tick = () => new Promise<void>((resolve) => setImmediate(resolve));

/**
 * The body's timers are simulated: every pause before a save and after a write fires when the
 * property says, never by the wall clock, so no draw depends on the machine's load.
 */
function simulated(): void {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
}

/** Settles `pending`, firing every timer it waits behind; the store's work runs between. */
async function drained<T>(pending: Promise<T>): Promise<T> {
  let done = false;
  const settled = pending.finally(() => {
    done = true;
  });
  while (!done) {
    vi.runOnlyPendingTimers();
    await tick();
  }
  return await settled;
}

/**
 * Lets every write the body already started land, firing no timer: a step that follows reads
 * the store as those writes left it, so a draw's outcome never depends on how fast they ran.
 */
async function landed(body: Body): Promise<void> {
  let done = false;
  void body.idle.finally(() => {
    done = true;
  });
  // A hang guard only: the loop ends when the writes land.
  for (let guard = 0; guard < 100_000 && !done; guard += 1) await tick();
}

/** Fires timers and lets the store work until `done` holds and no timer is left to fire. */
async function quiet(done: () => boolean = () => true): Promise<void> {
  // A hang guard only: the loop ends on the condition, never on a count of turns.
  for (let guard = 0; guard < 100_000; guard += 1) {
    if (done() && vi.getTimerCount() === 0) return;
    vi.runOnlyPendingTimers();
    await tick();
  }
}

async function settle(body: Body): Promise<void> {
  // A new block's marks and children land with the write after the one that inserts its row.
  for (let round = 0; round < 3; round += 1) await drained(body.flush());
}

/**
 * A body edited in one editor reads the same in a second editor opened on the same device: its
 * blocks are rows, their order the document's and each block's list of child ids, and their
 * content rich text whose styles and links are marks.
 */
test("drawn editor edits survive a reopen: blocks, nesting, order, styled and linked text", async () => {
  simulated();
  await hegel.testAsync(
    async (tc) => {
      const created = await client.mutation(api.documents.write, {});
      const id = created._id as Id<"documents">;
      const editor = BlockNoteEditor.create({
        initialContent: [{ type: "paragraph", content: "" }],
      });
      const body = new Body(client, editor, id);
      body.open();
      try {
        await drained(body.ready);
        for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 6 })); step > 0; step -= 1) {
          const document = editor.document;
          const at = document[tc.draw(gs.integers({ minValue: 0, maxValue: document.length - 1 }))];
          if (at === undefined) continue;
          switch (tc.draw(gs.sampledFrom(["insert", "nest", "edit", "remove", "move"] as const))) {
            case "insert":
              editor.insertBlocks([{ type: "paragraph", content: drawInline(tc) }], at, "after");
              break;
            case "nest":
              editor.updateBlock(at, {
                children: [...at.children, { type: "paragraph", content: drawInline(tc) }],
              });
              break;
            case "edit":
              editor.updateBlock(at, {
                type: tc.draw(gs.sampledFrom(["paragraph", "heading", "bulletListItem"] as const)),
                content: drawInline(tc),
              });
              break;
            case "remove":
              if (document.length > 1) editor.removeBlocks([at]);
              break;
            case "move": {
              const last = document.at(-1);
              if (last !== undefined && last.id !== at.id) {
                editor.removeBlocks([at]);
                editor.insertBlocks([at], last, "after");
              }
              break;
            }
          }
          await settle(body);
        }
        await settle(body);
        const other = BlockNoteEditor.create({
          initialContent: [{ type: "paragraph", content: "" }],
        });
        const reopened = new Body(client, other, id);
        reopened.open();
        await drained(reopened.ready);
        // A watch first answers what the client last read and then catches up; wait for that.
        await quiet(
          () =>
            JSON.stringify(spelled(other.document)) === JSON.stringify(spelled(editor.document)),
        );
        try {
          expect(spelled(other.document)).toEqual(spelled(editor.document));
        } finally {
          await drained(reopened.close());
        }
      } finally {
        await drained(body.close());
      }
    },
    { testCases: 40, derandomize: true, database: hegel.Database.disabled },
  );
}, 300_000);

/**
 * Typing keeps every key, whenever a write lands between keys: a body that writes while keys
 * arrive and reads its rows back never drops one, a leading space included.
 */
test("keys typed while writes land are all kept, spaces included", async () => {
  simulated();
  await hegel.testAsync(
    async (tc) => {
      const created = await client.mutation(api.documents.write, {});
      const id = created._id as Id<"documents">;
      const editor = BlockNoteEditor.create({
        initialContent: [{ type: "paragraph", content: "" }],
      });
      const body = new Body(client, editor, id);
      body.open();
      try {
        await drained(body.ready);
        const typed = tc.draw(
          gs.arrays(gs.sampledFrom(["a", "b", " "]), { minSize: 1, maxSize: 12 }),
        );
        let expected = "";
        for (const key of typed) {
          const block = editor.document.at(-1);
          if (block === undefined) throw new Error("the editor holds no block");
          editor.setTextCursorPosition(block, "end");
          editor.insertInlineContent(key);
          expected += key;
          switch (tc.draw(gs.sampledFrom(["none", "turn", "flush"] as const))) {
            case "turn":
              vi.advanceTimersToNextTimer();
              await tick();
              break;
            case "flush":
              await drained(body.flush());
              break;
            default:
          }
        }
        await settle(body);
        const shown = () =>
          editor.document
            .flatMap((block) => (Array.isArray(block.content) ? block.content : []))
            .map((item) => ("text" in item ? String(item.text) : ""))
            .join("");
        // The rows the editor shows catch up with every key once the writes' answers land.
        await quiet(() => shown() === expected);
        const text = editor.document.map((block) => JSON.stringify(block.content)).join("");
        expect(
          editor.document
            .flatMap((block) => (Array.isArray(block.content) ? block.content : []))
            .map((item) => ("text" in item ? String(item.text) : ""))
            .join(""),
          text,
        ).toBe(expected);
      } finally {
        await drained(body.close());
      }
    },
    { testCases: 30, derandomize: true, database: hegel.Database.disabled },
  );
}, 300_000);

/**
 * A body never saves a view older than the rows it holds: keys typed while another writer removes
 * text from the block, or the block itself, all land, and what the other writer removed stays
 * removed, however the keys, the saves and the removals interleave.
 */
test("keys typed while another writer removes text keep every key and none of the removed text", async () => {
  simulated();
  await hegel.testAsync(
    async (tc) => {
      const created = await client.mutation(api.documents.write, {});
      const id = created._id as Id<"documents">;
      const editor = BlockNoteEditor.create({
        initialContent: [{ type: "paragraph", content: "" }],
      });
      const body = new Body(client, editor, id);
      body.open();
      try {
        await drained(body.ready);
        const seed = "ABCDEFGH";
        const first = editor.document.at(-1);
        if (first === undefined) throw new Error("the editor holds no block");
        editor.setTextCursorPosition(first, "end");
        editor.insertInlineContent(seed);
        await settle(body);
        const stored = async () => {
          const page = await client.query(api.documents.blocks, {
            id,
            paginationOpts: { numItems: 64, cursor: null },
          });
          return page.page;
        };
        const removed = new Set<string>();
        let typed = "";
        let dropped = 0;
        for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 10 })); step > 0; step -= 1) {
          // The other writer reads the rows and removes in one step, as one transaction would:
          // every write the body started has landed first, so what it removes is what it read.
          await landed(body);
          switch (tc.draw(gs.sampledFrom(["key", "remove", "drop", "turn", "flush"] as const))) {
            case "key": {
              const key = tc.draw(gs.sampledFrom(["a", "b", " "]));
              // The editor ends in an empty paragraph it never writes: type into the block before.
              const last = editor.document.at(-2) ?? editor.document.at(-1);
              if (last === undefined) break;
              editor.setTextCursorPosition(last, "end");
              editor.insertInlineContent(key);
              typed += key;
              break;
            }
            case "remove": {
              const [row] = (await stored()).filter((candidate) =>
                /[A-H]/.test(candidate.content.text),
              );
              if (row === undefined) break;
              const letters = [...row.content.text].filter((scalar) => /[A-H]/.test(scalar));
              const gone =
                letters[tc.draw(gs.integers({ minValue: 0, maxValue: letters.length - 1 }))];
              if (gone === undefined) break;
              removed.add(gone);
              await client.mutation(api.documents.saveBody, {
                id,
                base: [row._id],
                removed: [],
                blocks: [
                  {
                    id: row._id,
                    key: row._id,
                    // The remover names the text it read, so its write retracts only `gone`.
                    base: { content: true, text: row.content.text, children: [] },
                    type: row.type,
                    props: row.props,
                    content: { text: row.content.text.replace(gone, ""), marks: [] },
                    children: [],
                  },
                ],
              });
              break;
            }
            case "drop": {
              const rows = await stored();
              const [row] = rows.filter((candidate) => /[A-H]/.test(candidate.content.text));
              if (row === undefined) break;
              for (const scalar of row.content.text) if (/[A-H]/.test(scalar)) removed.add(scalar);
              // Keys already saved into the block leave with it: the other writer removed them.
              dropped += [...row.content.text].filter((scalar) => !/[A-H]/.test(scalar)).length;
              await client.mutation(api.documents.saveBody, {
                id,
                base: rows.map((candidate) => candidate._id),
                removed: [row._id],
                blocks: rows
                  .filter((candidate) => candidate._id !== row._id)
                  .map((candidate) => ({
                    id: candidate._id,
                    key: candidate._id,
                    base: { content: false, children: [] },
                    type: candidate.type,
                    props: candidate.props,
                    content: candidate.content,
                    children: [],
                  })),
              });
              break;
            }
            case "turn":
              vi.advanceTimersToNextTimer();
              await tick();
              break;
            case "flush":
              await drained(body.flush());
              break;
          }
        }
        await settle(body);
        await quiet();
        await settle(body);
        const text = (await stored()).map((row) => row.content.text).join("");
        expect(
          [...text].filter((scalar) => !/[A-H]/.test(scalar)).join(""),
          `every key lands: ${JSON.stringify(text)}`,
        ).toBe(Array.from(typed).slice(dropped).join(""));
        for (const gone of removed)
          expect(text, `${gone} stays removed: ${JSON.stringify(text)}`).not.toContain(gone);
      } finally {
        await drained(body.close());
      }
    },
    { testCases: 40, derandomize: true, database: hegel.Database.disabled },
  );
}, 300_000);
