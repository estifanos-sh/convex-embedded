import { rm } from "node:fs/promises";
import { join } from "node:path";

import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexHttpClient } from "convex/browser";
import { expect, test } from "vitest";

import schema from "../../../../demos/app/convex/schema";
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";
import { api } from "../fixture/convex/_generated/api";
import * as documents from "../fixture/convex/documents";
import * as structured from "../fixture/convex/structured";
import type { Id } from "../fixture/convex/_generated/dataModel";
import { settings } from "../testkit/merge/history";
import { fixtureRemoteUrl } from "../testkit/remote";
import { waitUntil } from "../testkit/runtime";
import { Scratch } from "../testkit/scratch";
import { read as readTime } from "../testkit/time";
import { SignIn } from "../fixture/signin";

const remoteUrl = fixtureRemoteUrl();
// Hang guards only: every wait polls for the condition itself.
const SETTLE = 60_000;

type Node = { id: string; key: string; text: string };
type Snapshot = { tree: Array<Node | null> };

/** One device's store at a path, reopened in place as a page reload reopens it. */
class Device {
  readonly directory = Scratch.directory("embedded-reload-");
  client: ConvexEmbeddedClient | undefined;
  /** Every settlement the device traced, as `function outcome code`. */
  readonly settled: string[] = [];
  readonly events: string[] = [];
  readonly stops: Array<() => void> = [];

  /** Who the device is signed in as: a reopened device signs in again before it opens, as the demo does. */
  subject: string | null = null;

  async open(online = true): Promise<ConvexEmbeddedClient> {
    await this.client?.close();
    const client = new ConvexEmbeddedClient({
      modules: { documents, structured },
      path: join(this.directory, "embedded.sqlite3"),
      schema,
      ...(online ? { url: remoteUrl } : {}),
    });
    const subject = this.subject;
    if (subject !== null) client.auth.set(async () => await new SignIn(subject).token(readTime()));
    await client.open();
    this.client = client;
    this.stops.push(
      client.trace.subscribe((span) => {
        for (const event of span.events) {
          if (!["settled", "refused", "conflict"].includes(event.name)) continue;
          const attributes = event.attributes ?? {};
          this.events.push(`${event.name} ${JSON.stringify(attributes)}`);
          if (event.name === "settled")
            this.settled.push(`${String(attributes["function"])} ${String(attributes["outcome"])}`);
        }
        if (span.error) this.events.push(`error ${span.name} ${span.error}`);
      }),
    );
    return client;
  }

  /** Sign in mid-session, and wait until the deployment accepts the token. */
  async signIn(subject: string): Promise<void> {
    this.subject = subject;
    const client = this.client;
    if (client === undefined) throw new Error("device is closed");
    await new Promise<void>((resolve) => {
      client.auth.set(
        async () => await new SignIn(subject).token(readTime()),
        (accepted) => {
          if (accepted) resolve();
        },
      );
    });
  }

  async close(): Promise<void> {
    for (const stop of this.stops.splice(0)) stop();
    await this.client?.close();
    await rm(this.directory, { recursive: true, force: true });
  }
}

async function text(
  reader: ConvexEmbeddedClient | ConvexHttpClient,
  document: Id<"documents">,
): Promise<string | undefined> {
  const args = { document };
  const snapshot = (
    reader instanceof ConvexHttpClient
      ? await reader.query(api.structured.snapshot, args)
      : await reader.query(api.structured.snapshot, args)
  ) as Snapshot | null;
  return snapshot?.tree.find((node): node is Node => node !== null && node.key === "k")?.text;
}

/**
 * A device that reloads and then edits a collaborative text another device just edited
 * (`tests/browser/signlater.ts`, "b after a reloaded"): device b types into a block's rich text,
 * device a reopens its store at a drawn point around b's write, waits until it shows what it is
 * drawn to wait for, and types at the end of the text it shows. Every write that settles
 * `applied` renders, on the deployment and on both devices, once everything settles: a write the
 * deployment applied and nobody can see is lost, whatever every replica agrees on.
 */
test("a write made right after a reload renders wherever it settled applied", async () => {
  await hegel.testAsync(async (tc) => {
    const reload = tc.draw(gs.sampledFrom(["before", "during", "after"] as const));
    const waits = tc.draw(gs.booleans());
    const theirs = tc.draw(gs.text({ alphabet: "BC", minSize: 1, maxSize: 3 }));
    const ours = tc.draw(gs.text({ alphabet: "AD", minSize: 1, maxSize: 3 }));
    const at = tc.draw(gs.integers({ minValue: 0, maxValue: 4 }));
    // Whether a signs in after its first write, moving to its identity's partition, and then
    // types there before b's write, as the browser test's device does.
    const signs = tc.draw(gs.booleans());
    const signedWrite = signs && tc.draw(gs.booleans());
    const hosted = new ConvexHttpClient(remoteUrl);
    const [a, b] = [new Device(), new Device()];
    try {
      const slug = `reload-${crypto.randomUUID()}`;
      const left = await a.open();
      const right = await b.open();
      const document = await left.mutation(api.structured.create, { slug });
      const seeded = await left.mutation(api.structured.add, {
        document,
        parent: null,
        after: null,
        key: "k",
        text: "after ",
      });
      // A device holds only what a watch of it reads: the document by its slug, and its body.
      const watched = (client: ConvexEmbeddedClient, id: Id<"documents">) => {
        const stops = [
          client.watch(api.documents.read, { slug }).onUpdate(() => undefined),
          client.watch(api.structured.snapshot, { document: id }).onUpdate(() => undefined),
        ];
        return () => {
          for (const stop of stops) stop();
        };
      };
      a.stops.push(watched(left, document));
      b.stops.push(right.watch(api.documents.read, { slug }).onUpdate(() => undefined));
      const found = async (reader: ConvexEmbeddedClient | ConvexHttpClient) =>
        (reader instanceof ConvexHttpClient
          ? await reader.query(api.documents.read, { slug })
          : await reader.query(api.documents.read, { slug }))[0]?._id;
      const theirDocument = await waitUntil(
        () => found(right),
        (id) => id !== undefined,
        "the document on b",
        SETTLE,
      );
      const hostedDocument = await waitUntil(
        () => found(hosted),
        (id) => id !== undefined,
        "the document on the deployment",
        SETTLE,
      );
      if (theirDocument === undefined || hostedDocument === undefined) throw new Error("unseeded");
      b.stops.push(watched(right, theirDocument));
      await waitUntil(
        () => text(right, theirDocument),
        (held) => held === "after ",
        "the block on b",
        SETTLE,
      );
      const theirBlock = (
        (await right.query(api.structured.snapshot, { document: theirDocument })) as Snapshot
      ).tree.find((node): node is Node => node !== null)?.id;
      if (theirBlock === undefined) throw new Error("no block on b");

      const blockOf = async (client: ConvexEmbeddedClient) =>
        ((await client.query(api.structured.snapshot, { document })) as Snapshot | null)?.tree.find(
          (node): node is Node => node !== null && node.key === "k",
        )?.id;
      if (signs) {
        await a.signIn("ada");
        await waitUntil(
          () => text(left, document),
          (held) => held === "after ",
          "the block in a's signed-in partition",
          SETTLE,
        );
      }
      if (signedWrite) {
        const block = await blockOf(left);
        if (block === undefined) throw new Error("no block on a");
        await left.mutation(api.structured.type, {
          document,
          block: block as Id<"blocks">,
          index: Array.from("after ").length,
          text: "S",
        });
        await waitUntil(
          () => text(right, theirDocument),
          (held) => held?.includes("S") === true,
          "a's signed-in write on b",
          SETTLE,
        );
      }

      const reopen = async () => {
        const client = await a.open();
        a.stops.push(watched(client, document));
        return client;
      };
      let client = left;
      if (reload === "before") client = await reopen();
      const typed = right.mutation(api.structured.type, {
        document: theirDocument,
        block: theirBlock as Id<"blocks">,
        index: at,
        text: theirs,
      });
      if (reload === "during") client = await reopen();
      await typed;
      if (reload === "after") client = await reopen();
      if (waits)
        await waitUntil(
          () => text(client, document),
          (held) => held?.includes(theirs) === true,
          "b's write on a",
          SETTLE,
        );
      const shown = (await text(client, document)) ?? "";
      const block = (await blockOf(client)) ?? seeded;
      await client.mutation(api.structured.type, {
        document,
        block: block as Id<"blocks">,
        index: Array.from(shown).length,
        text: ours,
      });

      const want = (held: string | undefined) =>
        held !== undefined && held.includes(ours) && held.includes(theirs);
      const settledBoth = () =>
        a.settled.filter((line) => line.startsWith("structured:type")).length >= 1 &&
        b.settled.filter((line) => line.startsWith("structured:type")).length >= 1;
      const report = async () =>
        JSON.stringify({
          signs,
          signedWrite,
          reload,
          waits,
          theirs,
          ours,
          at,
          shown,
          hosted: await text(hosted, hostedDocument),
          a: await text(client, document),
          b: await text(right, theirDocument),
          aEvents: a.events,
          bEvents: b.events,
        });
      await waitUntil(async () => settledBoth(), Boolean, "both writes settled", SETTLE).catch(
        async (error: unknown) => {
          throw new Error(`${String(error)}\n${await report()}`);
        },
      );
      for (const line of [...a.settled, ...b.settled])
        expect(line, await report()).toMatch(/ applied$/);
      await waitUntil(
        async () => [
          await text(hosted, hostedDocument),
          await text(client, document),
          await text(right, theirDocument),
        ],
        (held) => held.every(want),
        "every applied write on every replica",
        SETTLE,
      ).catch(async (error: unknown) => {
        throw new Error(`${String(error)}\n${await report()}`);
      });
    } finally {
      await Promise.all([a.close(), b.close()]);
    }
  }, settings(24));
}, 1_800_000);

const PROPS = { backgroundColor: "default", textAlignment: "left", textColor: "default" };

/** Each top-level block of a document as `reader` holds it, in order. */
async function body(
  reader: ConvexEmbeddedClient | ConvexHttpClient,
  document: Id<"documents">,
): Promise<Node[]> {
  const args = { document };
  const snapshot = (
    reader instanceof ConvexHttpClient
      ? await reader.query(api.structured.snapshot, args)
      : await reader.query(api.structured.snapshot, args)
  ) as Snapshot | null;
  return (snapshot?.tree ?? []).filter((node): node is Node => node !== null);
}

/**
 * The demo editor's save (`demos/browser/vite/src/lib/body.ts`): every block it shows, each
 * marked with the text it last showed, the last one ending in `typed`.
 */
async function save(
  client: ConvexEmbeddedClient,
  document: Id<"documents">,
  shown: readonly Node[],
  typed: string,
): Promise<void> {
  await client.mutation(api.documents.saveBody, {
    id: document,
    base: shown.map((node) => node.id as Id<"blocks">),
    removed: [],
    blocks: shown.map((node, index) => ({
      id: node.id as Id<"blocks">,
      key: node.id,
      base: { content: true, text: node.text, children: [] },
      type: "paragraph",
      props: PROPS,
      content: {
        text: index === shown.length - 1 ? `${node.text}${typed}` : node.text,
        marks: [],
      },
      children: [],
    })),
  });
}

/**
 * The browser test's sequence through the demo's own `documents.saveBody`: device a writes two
 * blocks, may sign in, b appends to the last block, a reloads at a drawn point and appends to
 * the last block as it shows it. Every save settled `applied` renders on every replica.
 */
test("a body save made right after a reload renders wherever it settled applied", async () => {
  const drawn: string[] = [];
  await hegel.testAsync(async (tc) => {
    const reload = tc.draw(gs.sampledFrom(["before", "during", "after"] as const));
    const signs = tc.draw(gs.booleans());
    drawn.push(`${reload}${signs ? "+signs" : ""}`);
    const waits = tc.draw(gs.booleans());
    const theirs = tc.draw(gs.text({ alphabet: "BC", minSize: 1, maxSize: 4 }));
    const ours = tc.draw(gs.text({ alphabet: "AD", minSize: 1, maxSize: 4 }));
    const hosted = new ConvexHttpClient(remoteUrl);
    const [a, b] = [new Device(), new Device()];
    try {
      const slug = `reload-${crypto.randomUUID()}`;
      const left = await a.open();
      const right = await b.open();
      const watched = (client: ConvexEmbeddedClient, id: Id<"documents">) => {
        const stops = [
          client.watch(api.documents.read, { slug }).onUpdate(() => undefined),
          client.watch(api.structured.snapshot, { document: id }).onUpdate(() => undefined),
        ];
        return () => {
          for (const stop of stops) stop();
        };
      };
      const created = await left.mutation(api.documents.write, { slug });
      const document = created._id as Id<"documents">;
      a.stops.push(watched(left, document));
      // The demo's first save inserts the blocks; the next writes their order and content.
      const first = await left.mutation(api.documents.saveBody, {
        id: document,
        base: [],
        removed: [],
        blocks: ["before ", "after "].map((text, index) => ({
          key: `new${index}`,
          type: "paragraph",
          props: PROPS,
          content: { text, marks: [] },
          children: [],
        })),
      });
      const rows = Object.values(first);
      await left.mutation(api.documents.saveBody, {
        id: document,
        base: [],
        removed: [],
        blocks: rows.map((id, index) => ({
          id,
          key: `new${index}`,
          base: { content: false, children: [] },
          type: "paragraph",
          props: PROPS,
          content: { text: ["before ", "after "][index] ?? "", marks: [] },
          children: [],
        })),
      });
      b.stops.push(right.watch(api.documents.read, { slug }).onUpdate(() => undefined));
      const found = async (reader: ConvexEmbeddedClient | ConvexHttpClient) =>
        (reader instanceof ConvexHttpClient
          ? await reader.query(api.documents.read, { slug })
          : await reader.query(api.documents.read, { slug }))[0]?._id;
      const [theirDocument, hostedDocument] = await Promise.all(
        [right, hosted].map((reader) =>
          waitUntil(
            () => found(reader),
            (id) => id !== undefined,
            "the document",
            SETTLE,
          ),
        ),
      );
      if (theirDocument === undefined || hostedDocument === undefined) throw new Error("unseeded");
      b.stops.push(watched(right, theirDocument));
      const last = (nodes: readonly Node[]) => nodes.at(-1)?.text;
      await waitUntil(
        () => body(right, theirDocument),
        (nodes) => nodes.length === 2 && last(nodes) === "after ",
        "the blocks on b",
        SETTLE,
      );
      if (signs) {
        await a.signIn("ada");
        await waitUntil(
          () => body(left, document),
          (nodes) => nodes.length === 2,
          "the blocks in a's signed-in partition",
          SETTLE,
        );
      }

      const reopen = async () => {
        const client = await a.open();
        a.stops.push(watched(client, document));
        return client;
      };
      let client = left;
      if (reload === "before") client = await reopen();
      const typed = save(right, theirDocument, await body(right, theirDocument), theirs);
      if (reload === "during") client = await reopen();
      await typed;
      if (reload === "after") client = await reopen();
      if (waits)
        await waitUntil(
          () => body(client, document),
          (nodes) => last(nodes)?.includes(theirs) === true,
          "b's save on a",
          SETTLE,
        );
      const shown = await waitUntil(
        () => body(client, document),
        (nodes) => nodes.length === 2,
        "a's blocks after the reload",
        SETTLE,
      );
      await save(client, document, shown, ours);

      const want = (nodes: readonly Node[]) =>
        last(nodes)?.includes(ours) === true && last(nodes)?.includes(theirs) === true;
      const report = async () =>
        JSON.stringify({
          signs,
          reload,
          waits,
          theirs,
          ours,
          shown: shown.map((node) => node.text),
          hosted: (await body(hosted, hostedDocument)).map((node) => node.text),
          a: (await body(client, document)).map((node) => node.text),
          b: (await body(right, theirDocument)).map((node) => node.text),
          aEvents: a.events,
          bEvents: b.events,
        });
      const saves = (device: Device) =>
        device.settled.filter((line) => line.startsWith("documents:saveBody"));
      await waitUntil(
        async () => saves(a).length >= 1 && saves(b).length >= 1,
        Boolean,
        "both saves settled",
        SETTLE,
      ).catch(async (error: unknown) => {
        throw new Error(`${String(error)}\n${await report()}`);
      });
      for (const line of [...a.settled, ...b.settled])
        expect(line, await report()).toMatch(/ applied$/);
      await waitUntil(
        async () => [
          await body(hosted, hostedDocument),
          await body(client, document),
          await body(right, theirDocument),
        ],
        (held) => held.every(want),
        "every applied save on every replica",
        SETTLE,
      ).catch(async (error: unknown) => {
        throw new Error(`${String(error)}\n${await report()}`);
      });
    } finally {
      await Promise.all([a.close(), b.close()]);
    }
  }, settings(24));
  console.log(JSON.stringify({ cases: drawn.length, drawn }));
}, 1_800_000);

/**
 * A reopened device's mutation reads every row its own pages have answered: device a signs in,
 * writes a document's blocks, reopens its store signed in, and saves the moment its blocks page
 * answers with them. The save patches the blocks the page listed, never inserting copies of them,
 * and its text renders everywhere.
 */
test("a save made the moment a reopened device's blocks page answers patches the blocks it listed", async () => {
  await hegel.testAsync(async (tc) => {
    const signs = tc.draw(gs.booleans());
    const ours = tc.draw(gs.text({ alphabet: "AD", minSize: 1, maxSize: 4 }));
    const hosted = new ConvexHttpClient(remoteUrl);
    const a = new Device();
    try {
      const slug = `reload-${crypto.randomUUID()}`;
      let client = await a.open();
      const created = await client.mutation(api.documents.write, { slug });
      const document = created._id as Id<"documents">;
      a.stops.push(client.watch(api.documents.read, { slug }).onUpdate(() => undefined));
      const first = await client.mutation(api.documents.saveBody, {
        id: document,
        base: [],
        removed: [],
        blocks: ["before ", "after "].map((text, index) => ({
          key: `new${index}`,
          type: "paragraph",
          props: PROPS,
          content: { text, marks: [] },
          children: [],
        })),
      });
      const rows = Object.values(first);
      await client.mutation(api.documents.saveBody, {
        id: document,
        base: [],
        removed: [],
        blocks: rows.map((id, index) => ({
          id,
          key: `new${index}`,
          base: { content: false, children: [] },
          type: "paragraph",
          props: PROPS,
          content: { text: ["before ", "after "][index] ?? "", marks: [] },
          children: [],
        })),
      });
      if (signs) await a.signIn("ada");
      const hostedDocument = await waitUntil(
        async () => (await hosted.query(api.documents.read, { slug }))[0]?._id,
        (id) => id !== undefined,
        "the document on the deployment",
        SETTLE,
      );
      if (hostedDocument === undefined) throw new Error("unseeded");
      await waitUntil(
        async () => (await body(hosted, hostedDocument)).length,
        (count) => count === 2,
        "both blocks on the deployment",
        SETTLE,
      );

      // The reload: the store reopens signed in, and the page reads the document and its blocks.
      client = await a.open();
      const reopened = client;
      a.stops.push(reopened.watch(api.documents.read, { slug }).onUpdate(() => undefined));
      const page = reopened.watch(api.documents.blocks, {
        id: document,
        paginationOpts: { numItems: 64, cursor: null },
      });
      a.stops.push(page.onUpdate(() => undefined));
      const listed = await waitUntil(
        async () => page.localQueryResult()?.page ?? [],
        (blocks) => blocks.length === 2,
        "the blocks page on the reopened device",
        SETTLE,
      );
      const shown = listed.map((row) => ({ id: row._id, key: "", text: row.content.text }));
      // What the page answered, the store's own reads hold: the mutation that follows reads them.
      const held = await body(reopened, document);
      expect(
        held.map((node) => node.id),
        JSON.stringify({
          signs,
          listed: shown,
          held,
          document: await reopened.query(api.documents.read, { slug }),
          outline: await reopened.query(api.documents.outline, { id: document }).catch(String),
          events: a.events,
        }),
      ).toEqual(shown.map((node) => node.id));
      await save(reopened, document, shown, ours);
      const after = await body(reopened, document);
      const report = async () =>
        JSON.stringify({
          signs,
          listed: listed.map((row) => row._id),
          after: after.map((node) => [node.id, node.text]),
          hosted: (await body(hosted, hostedDocument)).map((node) => node.text),
          events: a.events,
        });
      expect(
        after.map((node) => node.id),
        await report(),
      ).toEqual(shown.map((node) => node.id));
      await waitUntil(
        async () => (await body(hosted, hostedDocument)).at(-1)?.text,
        (text) => text?.includes(ours) === true,
        "the save on the deployment",
        SETTLE,
      ).catch(async (error: unknown) => {
        throw new Error(`${String(error)}\n${await report()}`);
      });
    } finally {
      await a.close();
    }
  }, settings(24));
}, 1_800_000);

/**
 * A row held through a page that does not disclose its collaborative field holds that field only
 * as a manifest: a query reading it waits, online, for its own page to load the field and answers
 * its real state; offline it is refused `EMBEDDED_FIELD_PENDING`; and a mutation reading or writing
 * it is refused `EMBEDDED_FIELD_PENDING` with nothing committed, online or offline. None of them
 * sees the field's empty value.
 */
test("a field held only as a manifest is read in full, waited for, or refused, never empty", async () => {
  await hegel.testAsync(async (tc) => {
    const step = tc.draw(
      gs.sampledFrom(["query", "mutation", "offline-query", "offline-mutation"] as const),
    );
    const hosted = new ConvexHttpClient(remoteUrl);
    const [writer, reader] = [new Device(), new Device()];
    try {
      const slug = `manifest-${crypto.randomUUID()}`;
      const left = await writer.open();
      const created = await left.mutation(api.documents.write, { slug });
      const document = created._id as Id<"documents">;
      await left.mutation(api.documents.saveBody, {
        id: document,
        base: [],
        removed: [],
        blocks: ["one ", "two "].map((text, index) => ({
          key: `new${index}`,
          type: "paragraph",
          props: PROPS,
          content: { text, marks: [] },
          children: [],
        })),
      });
      const order = await waitUntil(
        async () => {
          const id = (await hosted.query(api.documents.read, { slug }))[0]?._id;
          return id === undefined ? [] : await hosted.query(api.documents.outline, { id });
        },
        (ids) => ids.length === 2,
        "the order on the deployment",
        SETTLE,
      );
      // The reader holds the row through the list, which never reads the document's body.
      let client = await reader.open();
      reader.stops.push(client.watch(api.documents.read, { slug }).onUpdate(() => undefined));
      const theirs = await waitUntil(
        async () => (await client.query(api.documents.read, { slug }))[0]?._id,
        (id) => id !== undefined,
        "the row on the reader",
        SETTLE,
      );
      if (theirs === undefined) throw new Error("unheld");
      if (step.startsWith("offline")) client = await reader.open(false);
      const pending = (error: unknown) =>
        error instanceof Error && "code" in error && error.code === "EMBEDDED_FIELD_PENDING";
      if (step === "query") {
        const read = await client.query(api.documents.outline, { id: theirs });
        expect(read).toHaveLength(order.length);
      } else if (step === "offline-query") {
        await expect(client.query(api.documents.outline, { id: theirs })).rejects.toSatisfy(
          pending,
        );
      } else {
        await expect(
          client.mutation(api.documents.saveBody, {
            id: theirs,
            base: [],
            removed: [],
            blocks: [],
          }),
        ).rejects.toSatisfy(pending);
        const rows = await client.query(api.documents.read, { slug });
        expect(rows).toHaveLength(1);
      }
    } finally {
      await Promise.all([writer.close(), reader.close()]);
    }
  }, settings(16));
}, 1_800_000);
