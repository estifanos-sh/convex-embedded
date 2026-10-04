import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";
import { afterAll, beforeAll, expect, test } from "vitest";

import { api } from "../../../app/convex/_generated/api";
import * as documents from "../../../app/convex/documents";
import * as meta from "../../../app/convex/meta";
import * as review from "../../../app/convex/review";
import schema from "../../../app/convex/schema";
import { Title } from "../../../app/lib/title";

let directory: string;
let client: ConvexEmbeddedClient;

beforeAll(async () => {
  directory = mkdtempSync(join(tmpdir(), "convex-embedded-title-"));
  client = new ConvexEmbeddedClient({
    modules: {
      documents: documents as unknown as Record<string, unknown>,
      meta: meta as unknown as Record<string, unknown>,
      review: review as unknown as Record<string, unknown>,
    },
    path: join(directory, "title.sqlite3"),
    schema,
  });
  await client.open();
}, 120_000);

afterAll(async () => {
  await client?.close();
  rmSync(directory, { force: true, recursive: true });
});

const turn = () => new Promise<void>((resolve) => setImmediate(resolve));

type Step =
  | { type: "insert"; at: number; scalar: string }
  | { type: "delete"; at: number }
  | { type: "touch" }
  | { type: "like" }
  | { type: "lag" }
  | { type: "deliver" }
  | { type: "create" }
  | { type: "watch"; query: "read" | "meta" | "review" }
  | { type: "turns"; count: number }
  | { type: "settle" };

const step = gs.oneOf(
  gs
    .tuples(gs.integers({ minValue: 0, maxValue: 64 }), gs.sampledFrom(["a", "a", "b", "é", "😀"]))
    .map(([at, scalar]: [number, string]): Step => ({ type: "insert", at, scalar })),
  gs.integers({ minValue: 0, maxValue: 64 }).map((at: number): Step => ({ type: "delete", at })),
  gs.just<Step>({ type: "touch" }),
  gs.just<Step>({ type: "like" }),
  gs.just<Step>({ type: "lag" }),
  gs.just<Step>({ type: "deliver" }),
  gs.just<Step>({ type: "create" }),
  gs
    .sampledFrom(["read", "meta", "review"] as const)
    .map((query: "read" | "meta" | "review"): Step => ({ type: "watch", query })),
  gs
    .integers({ minValue: 1, maxValue: 4 })
    .map((count: number): Step => ({ type: "turns", count })),
  gs.just<Step>({ type: "settle" }),
);

test("a typed title is shown and stored exactly as typed, whatever order its saves and reads interleave in", async () => {
  await hegel.testAsync(
    async (tc) => {
      const created = await client.mutation(api.documents.write, { slug: "t", title: "" });
      const id = created._id;
      // A browser's watch answers from a worker, so its reads can lag the keystrokes; the worker
      // posts every read taken before a write ahead of that write's result, so a lagging read
      // reaches the binding before the write it predates resolves, never after.
      let lagging = false;
      const held: string[] = [];
      const title = new Title(async (edit) => {
        const result = await client.mutation(api.documents.editTitle, { id, ...edit });
        for (const read of held.splice(0)) deliver(read);
        return result;
      }, created.title);
      let typed: string[] = Array.from(created.title);
      const shown: string[] = [];
      // The app hands each read to the binding as the watch delivers it; while lagging, reads are
      // held and delivered later, in the order the store took them.
      const watch = client.watch(api.documents.read, { id });
      const deliver = (read: string) => {
        title.read(read);
        if (title.draft !== typed.join("")) shown.push(title.draft);
      };
      const stop = watch.onUpdate(() => {
        const row = watch.localQueryResult()?.[0];
        if (row === undefined) return;
        if (lagging) held.push(row.title);
        else deliver(row.title);
      });
      const failures: unknown[] = [];
      const touches: Promise<unknown>[] = [];
      // Other queries the page watches beside the title: the open document's likes and status,
      // and the same row read again, each re-run by the writes that reach it.
      const others: Array<() => void> = [];
      try {
        for (const drawn of tc.draw(gs.arrays(step, { maxSize: 40 }))) {
          switch (drawn.type) {
            case "insert":
            case "delete": {
              const at = drawn.at % (typed.length + 1);
              if (drawn.type === "delete" && at === typed.length) break;
              typed =
                drawn.type === "insert"
                  ? typed.toSpliced(at, 0, drawn.scalar)
                  : typed.toSpliced(at, 1);
              title.type(typed.join("")).catch((error: unknown) => failures.push(error));
              break;
            }
            case "touch":
              touches.push(client.mutation(api.documents.write, { id, updatedAt: touches.length }));
              break;
            case "like":
              touches.push(client.mutation(api.meta.updateLikes, { id, delta: 1 }));
              break;
            case "create":
              touches.push(client.mutation(api.documents.write, { slug: "o", title: "other" }));
              break;
            case "watch": {
              const other =
                drawn.query === "read"
                  ? client.watch(api.documents.read, { id })
                  : drawn.query === "meta"
                    ? client.watch(api.meta.get, { id })
                    : client.watch(api.review.get, { id });
              others.push(other.onUpdate(() => other.localQueryResult()));
              break;
            }
            case "lag":
              lagging = true;
              break;
            case "deliver":
              lagging = false;
              for (const read of held.splice(0)) deliver(read);
              break;
            case "turns":
              for (let index = 0; index < drawn.count; index += 1) await turn();
              break;
            case "settle":
              await title.settled;
              break;
          }
          expect(title.draft).toBe(typed.join(""));
        }
        await title.settled;
        await Promise.all(touches);
        lagging = false;
        for (const read of held.splice(0)) deliver(read);
        const written = typed.join("");
        // The watch answers once the store holds every write; the test's timeout is the hang guard.
        await new Promise<void>((resolve) => {
          const caught = () => watch.localQueryResult()?.[0]?.title === written;
          if (caught()) return resolve();
          const off = watch.onUpdate(() => {
            if (!caught()) return;
            off();
            resolve();
          });
        });
        expect(failures).toEqual([]);
        expect(shown).toEqual([]);
        expect(title.draft).toBe(written);
        expect((await client.query(api.documents.read, { id }))[0]?.title).toBe(written);
        expect(watch.localQueryResult()?.[0]?.title).toBe(written);
      } finally {
        stop();
        for (const other of others) other();
      }
    },
    { testCases: 100, derandomize: true, database: hegel.Database.disabled },
  );
}, 300_000);
