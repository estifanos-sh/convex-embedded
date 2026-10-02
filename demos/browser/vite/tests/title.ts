import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";
import { afterAll, beforeAll, expect, test } from "vitest";

import { api } from "../../../app/convex/_generated/api";
import * as documents from "../../../app/convex/documents";
import schema from "../../../app/convex/schema";
import { Title } from "../../../app/lib/title";

let directory: string;
let client: ConvexEmbeddedClient;

beforeAll(async () => {
  directory = mkdtempSync(join(tmpdir(), "convex-embedded-title-"));
  client = new ConvexEmbeddedClient({
    modules: { documents: documents as unknown as Record<string, unknown> },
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
  | { type: "turns"; count: number }
  | { type: "settle" };

const step = gs.oneOf(
  gs
    .tuples(gs.integers({ minValue: 0, maxValue: 64 }), gs.sampledFrom(["a", "a", "b", "é", "😀"]))
    .map(([at, scalar]: [number, string]): Step => ({ type: "insert", at, scalar })),
  gs.integers({ minValue: 0, maxValue: 64 }).map((at: number): Step => ({ type: "delete", at })),
  gs.just<Step>({ type: "touch" }),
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
      const title = new Title(
        (edit) => client.mutation(api.documents.editTitle, { id, ...edit }),
        created.title,
      );
      let typed: string[] = Array.from(created.title);
      const shown: string[] = [];
      // The app hands each read to the binding as the watch delivers it.
      const watch = client.watch(api.documents.read, { id });
      const stop = watch.onUpdate(() => {
        const row = watch.localQueryResult()?.[0];
        if (row === undefined) return;
        title.read(row.title);
        if (title.draft !== typed.join("")) shown.push(title.draft);
      });
      const failures: unknown[] = [];
      const touches: Promise<unknown>[] = [];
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
      }
    },
    { testCases: 100 },
  );
}, 300_000);
