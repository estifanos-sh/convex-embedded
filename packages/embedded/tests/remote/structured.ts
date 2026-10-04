import { rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";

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
import { Partition } from "../testkit/partition";
import { fixtureRemoteUrl } from "../testkit/remote";
import { waitUntil } from "../testkit/runtime";
import { Scratch } from "../testkit/scratch";

/**
 * The structured-editor workload under the current model (AGENTS.md, "Fields"): a document whose
 * blocks are rows with their own rich text, ordered by `e.list(v.id("blocks"))` on the document
 * and on each block, edited with plain inserts, patches and deletes by two to four devices that
 * drop offline and reopen at drawn steps (`tests/fixture/convex/structured.ts`).
 */

const remoteUrl = fixtureRemoteUrl();
// Hang guards only: every wait polls for the condition itself.
const SETTLE = 90_000;

type Node = { id: string; key: string; text: string; marks: unknown[]; children: Node[] };
type Snapshot = {
  title: string;
  tree: Array<Node | null>;
  loose: string[];
  comments: Array<{ key: string; block: string | null }>;
};

/** A snapshot with every replica-local id taken out, as replicas compare. */
function bare(snapshot: Snapshot | null): unknown {
  if (snapshot === null) return null;
  const strip = (node: Node | null): unknown =>
    node === null
      ? null
      : { key: node.key, text: node.text, marks: node.marks, children: node.children.map(strip) };
  return { ...snapshot, tree: snapshot.tree.map(strip) };
}

/** Every block of a snapshot's tree, with its parent's id. */
function blocks(snapshot: Snapshot): Array<{ node: Node; parent: string | null }> {
  const found: Array<{ node: Node; parent: string | null }> = [];
  const walk = (nodes: ReadonlyArray<Node | null>, parent: string | null) => {
    for (const node of nodes)
      if (node !== null) {
        found.push({ node, parent });
        walk(node.children, node.id);
      }
  };
  walk(snapshot.tree, null);
  return found;
}

/** Devices replicating one document, each naming it by its own id, and the deployment. */
class Devices {
  readonly hosted = new ConvexHttpClient(remoteUrl);
  readonly directories: string[];
  readonly clients: Array<ConvexEmbeddedClient | undefined>;
  readonly online: boolean[];
  readonly documents: Array<Id<"documents"> | undefined>;
  readonly stops: Array<() => void> = [];
  /** Every replication event each device reported, in order. */
  readonly events: string[][] = [[], [], [], []];
  /**
   * Each device's whole trace, in order: every span it closed, its connection transitions, and
   * the steps the case drew for it, each with the time it was taken. Written out only when the
   * case fails.
   */
  readonly traces: unknown[][] = [[], [], [], []];
  hostedDocument: Id<"documents"> | undefined;

  constructor(count: number) {
    this.directories = Array.from({ length: count }, (_, device) =>
      Scratch.directory(`embedded-structured-${device}-`),
    );
    this.clients = this.directories.map(() => undefined);
    this.online = this.directories.map(() => false);
    this.documents = this.directories.map(() => undefined);
  }

  client(device: number): ConvexEmbeddedClient {
    const client = this.clients[device];
    if (client === undefined) throw new Error(`device ${device} is closed`);
    return client;
  }

  document(device: number): Id<"documents"> {
    const document = this.documents[device];
    if (document === undefined) throw new Error(`device ${device} holds no document`);
    return document;
  }

  /** A cuttable proxy each device may reach the deployment through, in place of the URL. */
  readonly proxies: Array<Partition | undefined> = [];

  async open(device: number, online: boolean): Promise<void> {
    await this.clients[device]?.close();
    const client = new ConvexEmbeddedClient({
      modules: { documents, structured },
      path: join(this.directories[device] ?? "", "embedded.sqlite3"),
      schema,
      ...(online ? { url: this.proxies[device]?.url ?? remoteUrl } : {}),
    });
    await client.open();
    this.clients[device] = client;
    const trace = this.traces[device];
    trace?.push({ at: Date.now(), open: { online } });
    this.stops.push(
      client.connection.subscribe((state) => trace?.push({ at: Date.now(), connection: state })),
    );
    this.stops.push(
      client.trace.subscribe((span) => {
        if (span.end !== undefined)
          trace?.push({
            at: Date.now(),
            span: span.name,
            start: span.start,
            end: span.end,
            attributes: span.attributes,
            events: span.events,
            ...(span.error === undefined ? {} : { error: String(span.error) }),
          });
        for (const event of span.events)
          if (["settled", "refused", "conflict"].includes(event.name))
            this.events[device]?.push(`${event.name} ${JSON.stringify(event.attributes)}`);
        if (span.error) this.events[device]?.push(`error ${span.name} ${span.error}`);
        if (span.name === "remote.tick" && typeof span.attributes["error"] === "string")
          this.events[device]?.push(`tick error ${span.attributes["error"]}`);
      }),
    );
    this.online[device] = online;
    const document = this.documents[device];
    if (online && document !== undefined)
      this.stops.push(
        client.watch(api.structured.snapshot, { document }).onUpdate(() => undefined),
      );
  }

  async seed(slug: string): Promise<void> {
    for (const device of this.directories.keys()) await this.open(device, true);
    this.documents[0] = await this.client(0).mutation(api.structured.create, { slug });
    this.stops.push(
      this.client(0)
        .watch(api.structured.snapshot, { document: this.document(0) })
        .onUpdate(() => undefined),
    );
    this.hostedDocument = await this.found(this.hosted, slug, "the deployment");
    for (const device of this.directories.keys()) {
      if (device === 0) continue;
      const client = this.client(device);
      this.stops.push(client.watch(api.documents.read, { slug }).onUpdate(() => undefined));
      this.documents[device] = await this.found(client, slug, `device ${device}`);
      this.stops.push(
        client
          .watch(api.structured.snapshot, { document: this.document(device) })
          .onUpdate(() => undefined),
      );
    }
  }

  async found(
    client: ConvexEmbeddedClient | ConvexHttpClient,
    slug: string,
    where: string,
  ): Promise<Id<"documents">> {
    const id = await waitUntil(
      async () =>
        (client instanceof ConvexHttpClient
          ? await client.query(api.documents.read, { slug })
          : await client.query(api.documents.read, { slug }))[0]?._id,
      (found) => found !== undefined,
      `${slug} on ${where}`,
      SETTLE,
    );
    if (id === undefined) throw new Error(`${slug} never reached ${where}`);
    return id;
  }

  async read(device: number | "hosted"): Promise<Snapshot> {
    let snapshot: unknown;
    if (device === "hosted") {
      const hosted = this.hostedDocument;
      if (hosted === undefined) throw new Error("no hosted document");
      snapshot = await this.hosted.query(api.structured.snapshot, { document: hosted });
    } else
      snapshot = await this.client(device).query(api.structured.snapshot, {
        document: this.document(device),
      });
    return snapshot as Snapshot;
  }

  /** Write every device's trace to a file of its own, for a case that failed. */
  async dump(): Promise<string> {
    const path = join(tmpdir(), `embedded-structured-${crypto.randomUUID()}.json`);
    await writeFile(
      path,
      JSON.stringify(this.traces, (_, value: unknown) =>
        typeof value === "bigint" ? `${value}n` : value,
      ),
    );
    return path;
  }

  async close(): Promise<void> {
    for (const stop of this.stops) {
      try {
        stop();
      } catch {
        // A watch of a client already closed has nothing left to stop.
      }
    }
    for (const client of this.clients) await client?.close();
    for (const proxy of this.proxies) await proxy?.close();
    await Promise.all(
      this.directories.map((directory) => rm(directory, { recursive: true, force: true })),
    );
  }
}

const KINDS = [
  "add",
  "nest",
  "move",
  "type",
  "mark",
  "split",
  "merge",
  "remove",
  "retitle",
  "comment",
  "offline",
  "online",
  "reopen",
] as const;

/**
 * Drawn concurrent editing of one structured document by two to four devices, offline included:
 * block inserts at the top and nested, moves across parents, typing and marks in a block's rich
 * text, splits and merges, deletes racing other devices' edits, document retitles, and comments
 * naming blocks by id. A local refusal (a block this device saw deleted) authors nothing; a
 * replay the deployment's run refuses settles as a refusal. Once every device is online, every
 * device and the deployment hold one document: the same tree, texts, marks, title, loose blocks
 * and comments, each comment naming the block it was written on wherever that block moved, or
 * nothing once it is deleted. A device reopened offline reads exactly what it read before it
 * closed.
 */
test("concurrent structured editing by devices offline and online converges on every replica", async () => {
  const tally = new Map<string, number>();
  let dangling = 0;
  await hegel.testAsync(async (tc) => {
    const count = tc.draw(gs.integers({ minValue: 2, maxValue: 4 }));
    const steps = tc.draw(gs.integers({ minValue: 8, maxValue: 24 }));
    const devices = new Devices(count);
    // Each device reaches the deployment over its own link, some as far away as a cloud region.
    for (const device of devices.directories.keys())
      devices.proxies[device] = await Partition.open(
        remoteUrl,
        tc.draw(gs.sampledFrom([0, 15, 60])),
      );
    let keys = 0;
    // The block each comment was written on, by key.
    const commented = new Map<string, string>();
    // Always one draw of one range: what a device holds varies with timing, and Hegel replays a
    // case only while its draws keep their shape.
    const pick = <T>(items: readonly T[]): T | undefined => {
      const at = tc.draw(gs.integers({ minValue: 0, maxValue: 63 }));
      return items.length === 0 ? undefined : items[at % items.length];
    };
    try {
      await devices.seed(`structured-${crypto.randomUUID()}`);
      for (let step = 0; step < steps; step += 1) {
        const device = tc.draw(gs.integers({ minValue: 0, maxValue: count - 1 }));
        const kind = tc.draw(gs.sampledFrom(KINDS));
        devices.traces[device]?.push({ at: Date.now(), step, kind });
        tally.set(kind, (tally.get(kind) ?? 0) + 1);
        const client = devices.client(device);
        const document = devices.document(device);
        const held = blocks(await devices.read(device));
        const target = pick(held);
        const key = `k${(keys += 1)}`;
        const text = tc.draw(gs.text({ alphabet: "abc", minSize: 1, maxSize: 3 }));
        const index = tc.draw(gs.integers({ minValue: 0, maxValue: 6 }));
        const run = async (call: () => Promise<unknown>) => {
          try {
            await call();
          } catch (error) {
            // A write the device's own run refuses (a block it saw deleted, a cycle) lands nothing.
            if (!String(error).includes("missing") && !String(error).includes("cycle")) throw error;
          }
        };
        const id = (node: Node) => node.id as Id<"blocks">;
        switch (kind) {
          case "add":
          case "nest": {
            const parent = kind === "nest" && target !== undefined ? id(target.node) : null;
            const siblings = held.filter((block) => block.parent === parent);
            const after = pick(siblings);
            await run(() =>
              client.mutation(api.structured.add, {
                document,
                parent,
                after: after === undefined ? null : id(after.node),
                key,
                text,
              }),
            );
            break;
          }
          case "move": {
            const parent = pick([null, ...held.map((block) => id(block.node))]) ?? null;
            const after = pick(held.filter((block) => block.parent === parent));
            if (target !== undefined)
              await run(() =>
                client.mutation(api.structured.move, {
                  document,
                  block: id(target.node),
                  parent,
                  after: after === undefined ? null : id(after.node),
                }),
              );
            break;
          }
          case "type":
            if (target !== undefined)
              await run(() =>
                client.mutation(api.structured.type, {
                  document,
                  block: id(target.node),
                  index,
                  text,
                }),
              );
            break;
          case "mark":
            if (target !== undefined)
              await run(() =>
                client.mutation(api.structured.mark, {
                  document,
                  block: id(target.node),
                  from: index,
                  to: index + 2,
                  key: text,
                }),
              );
            break;
          case "split":
            if (target !== undefined)
              await run(() =>
                client.mutation(api.structured.split, {
                  document,
                  block: id(target.node),
                  at: index,
                  key,
                }),
              );
            break;
          case "merge": {
            const next = pick(held.filter((block) => block.node.id !== target?.node.id));
            if (target !== undefined && next !== undefined)
              await run(() =>
                client.mutation(api.structured.merge, {
                  document,
                  block: id(target.node),
                  next: id(next.node),
                }),
              );
            break;
          }
          case "remove":
            if (target !== undefined)
              await run(() =>
                client.mutation(api.structured.remove, { document, block: id(target.node) }),
              );
            break;
          case "retitle":
            await run(() => client.mutation(api.structured.retitle, { document, index, text }));
            break;
          case "comment":
            if (target !== undefined) {
              commented.set(key, target.node.key);
              await run(() =>
                client.mutation(api.structured.comment, { document, block: id(target.node), key }),
              );
            }
            break;
          case "offline":
            if (devices.online[device]) await devices.open(device, false);
            break;
          case "online":
            if (!devices.online[device]) await devices.open(device, true);
            break;
          case "reopen": {
            // Cut off first: an online device keeps taking pulls until it closes.
            if (devices.online[device]) await devices.open(device, false);
            const before = await devices.read(device);
            await devices.open(device, false);
            expect(await devices.read(device), `device ${device} reopened`).toEqual(before);
            break;
          }
        }
      }
      for (const device of devices.directories.keys())
        if (!devices.online[device]) await devices.open(device, true);

      const settled = await waitUntil(
        async () => {
          const hosted = bare(await devices.read("hosted"));
          for (const device of devices.directories.keys())
            if (!isDeepStrictEqual(bare(await devices.read(device)), hosted)) return undefined;
          return hosted;
        },
        (found) => found !== undefined,
        "every replica holding the deployment's document",
        SETTLE,
      ).catch(async (error: unknown) => {
        const held = await Promise.all(
          ["hosted" as const, ...devices.directories.keys()].map(async (device) =>
            JSON.stringify(bare(await devices.read(device))),
          ),
        );
        const failure = `${String(error)}\n${held.join("\n")}\n${devices.events
          .map((events, device) => `device ${device}:\n${events.join("\n")}`)
          .join("\n")}`;
        throw new Error(failure);
      });
      const hosted = await devices.read("hosted");
      const present = new Set(blocks(hosted).map((block) => block.node.key));
      // A comment follows its block wherever it moved, and names nothing once it is deleted.
      for (const comment of hosted.comments) {
        const written = commented.get(comment.key);
        const held =
          written !== undefined && (present.has(written) || hosted.loose.includes(written));
        expect(comment.block, `comment ${comment.key} on ${written}`).toBe(held ? written : null);
      }
      expect(settled).toBeDefined();
      dangling += hosted.comments.filter((comment) => comment.block === null).length;
    } catch (error) {
      // Printed as it fails: a case that later passes is reported only as flaky.
      if (!(error instanceof Error && error.name === "StopTestError"))
        console.error(
          `a drawn case failed: ${error instanceof Error ? error.stack : String(error)}\ntrace: ${await devices.dump()}`,
        );
      throw error;
    } finally {
      await devices.close();
    }
  }, settings(40));
  console.log(JSON.stringify({ steps: Object.fromEntries(tally), dangling }));
}, 1_800_000);

/**
 * The drawn case that does not converge, as a script: three devices; device 1 offline while
 * device 0 retitles, then device 1 retitles; device 0 adds a block, splits it twice, merges the
 * last into the first, adds another, and device 1 goes offline before everyone comes back.
 */
test("the scripted stall: device 0 converges after its retitle, splits and merge", async () => {
  const devices = new Devices(3);
  try {
    await devices.seed(`structured-${crypto.randomUUID()}`);
    const [zero, one] = [devices.document(0), devices.document(1)];
    await devices.open(1, false);
    await devices
      .client(0)
      .mutation(api.structured.retitle, { document: zero, index: 1, text: "bbb" });
    await devices.open(1, true);
    await devices
      .client(1)
      .mutation(api.structured.retitle, { document: one, index: 6, text: "aaa" });
    const k10 = await devices.client(0).mutation(api.structured.add, {
      document: zero,
      parent: null,
      after: null,
      key: "k10",
      text: "c",
    });
    await devices.open(2, false);
    const k14 = await devices.client(0).mutation(api.structured.split, {
      document: zero,
      block: k10,
      at: 4,
      key: "k14",
    });
    const k15 = await devices.client(0).mutation(api.structured.split, {
      document: zero,
      block: k10,
      at: 2,
      key: "k15",
    });
    await devices
      .client(0)
      .mutation(api.structured.merge, { document: zero, block: k14, next: k10 });
    await devices.client(0).mutation(api.structured.add, {
      document: zero,
      parent: null,
      after: k15,
      key: "k17",
      text: "cc",
    });
    await devices.open(1, false);
    for (const device of [1, 2]) await devices.open(device, true);
    const report = async () =>
      JSON.stringify(
        await Promise.all(
          ["hosted" as const, 0, 1, 2].map(async (device) => bare(await devices.read(device))),
        ),
      );
    await waitUntil(
      async () => {
        const hosted = bare(await devices.read("hosted"));
        for (const device of [0, 1, 2])
          if (!isDeepStrictEqual(bare(await devices.read(device)), hosted)) return false;
        return true;
      },
      (done) => done,
      "every replica converged",
      30_000,
    ).catch(async (error: unknown) => {
      throw new Error(
        `${String(error)}\n${await report()}\n${devices.events.map((events, at) => `device ${at}:\n  ${events.join("\n  ")}`).join("\n")}`,
      );
    });
  } finally {
    await devices.close();
  }
}, 300_000);

/**
 * A device whose replay of a document-row write the deployment rejects keeps receiving that row:
 * device 0 retitles while device 1 is offline, device 1 retitles after it, and device 0, offline,
 * moves a block device 1 deleted; the move settles `EMBEDDED_REJECTED`, and device 0 still
 * converges on the deployment's title and order.
 */
test("a device whose document write is rejected keeps receiving the document", async () => {
  const devices = new Devices(2);
  try {
    await devices.seed(`structured-${crypto.randomUUID()}`);
    const [zero, one] = [devices.document(0), devices.document(1)];
    const block = await devices.client(0).mutation(api.structured.add, {
      document: zero,
      parent: null,
      after: null,
      key: "k",
      text: "x",
    });
    const theirs = await waitUntil(
      async () => blocks(await devices.read(1))[0]?.node.id,
      (found) => found !== undefined,
      "the block on device 1",
      30_000,
    );
    await devices.open(1, false);
    await devices
      .client(0)
      .mutation(api.structured.retitle, { document: zero, index: 0, text: "bbb" });
    await waitUntil(
      async () => (await devices.read("hosted")).title,
      (title) => title.includes("bbb"),
      "device 0's retitle on the deployment",
      30_000,
    );
    // Cut off before device 1 deletes the block, so device 0 still holds the block it moves.
    await devices.open(0, false);
    await devices.open(1, true);
    await devices
      .client(1)
      .mutation(api.structured.retitle, { document: one, index: 6, text: "aaa" });
    await devices
      .client(1)
      .mutation(api.structured.remove, { document: one, block: theirs as never });
    await waitUntil(
      async () => (await devices.read("hosted")).tree.length,
      (length) => length === 0,
      "the removal on the deployment",
      30_000,
    );
    await devices
      .client(0)
      .mutation(api.structured.move, { document: zero, block, parent: null, after: null });
    await devices.client(0).mutation(api.structured.add, {
      document: zero,
      parent: null,
      after: block,
      key: "later",
      text: "y",
    });
    await devices.open(0, true);
    await waitUntil(
      async () =>
        isDeepStrictEqual(bare(await devices.read(0)), bare(await devices.read("hosted"))),
      (done) => done,
      "device 0 holding the deployment's document",
      30_000,
    ).catch(async (error: unknown) => {
      throw new Error(
        `${String(error)}\n${JSON.stringify([bare(await devices.read("hosted")), bare(await devices.read(0))])}\n${devices.events[0]?.join("\n")}`,
      );
    });
    expect(
      devices.events[0]?.some(
        (event) => event.includes('"function":"structured:move"') && event.includes('"rejected"'),
      ),
      devices.events[0]?.join("\n"),
    ).toBe(true);
  } finally {
    await devices.close();
  }
}, 300_000);

/**
 * A device that writes while its socket is down keeps receiving once it returns (AGENTS.md,
 * "Pages": Converge): device 0, cut off, makes one drawn edit of the document, device 1 retitles
 * it, device 0's socket returns and its write lands, and device 0 converges on the deployment's
 * document and on a block device 1 adds after. An edit that deletes a block (a remove, a merge)
 * settles before a page answer read ahead of it, which still names the block: that answer is
 * stale and the page is read again ("Pages": Taken).
 */
test("a device that edited while cut off keeps receiving once its socket returns", async () => {
  await hegel.testAsync(async (tc) => {
    const op = tc.draw(
      gs.sampledFrom(["retitle", "type", "move", "nest", "remove", "merge"] as const),
    );
    const devices = new Devices(2);
    devices.proxies[0] = await Partition.open(remoteUrl);
    const partition = devices.proxies[0];
    try {
      await devices.seed(`structured-${crypto.randomUUID()}`);
      const [zero, one] = [devices.document(0), devices.document(1)];
      const client = devices.client(0);
      const a = await client.mutation(api.structured.add, {
        document: zero,
        parent: null,
        after: null,
        key: "a",
        text: "aa",
      });
      const b = await client.mutation(api.structured.add, {
        document: zero,
        parent: null,
        after: a,
        key: "b",
        text: "bb",
      });
      await waitUntil(
        async () => (await devices.read(1)).tree.length,
        (count) => count === 2,
        "both blocks on device 1",
        30_000,
      );
      partition.down();
      const document = zero;
      if (op === "retitle")
        await client.mutation(api.structured.retitle, { document, index: 0, text: "x" });
      if (op === "type")
        await client.mutation(api.structured.type, { document, block: a, index: 0, text: "x" });
      if (op === "move")
        await client.mutation(api.structured.move, {
          document,
          block: b,
          parent: null,
          after: null,
        });
      if (op === "nest")
        await client.mutation(api.structured.move, { document, block: b, parent: a, after: null });
      if (op === "remove") await client.mutation(api.structured.remove, { document, block: b });
      if (op === "merge")
        await client.mutation(api.structured.merge, { document, block: a, next: b });
      await devices
        .client(1)
        .mutation(api.structured.retitle, { document: one, index: 0, text: "y" });
      partition.up();
      await devices.client(1).mutation(api.structured.add, {
        document: one,
        parent: null,
        after: null,
        key: "later",
        text: "z",
      });
      await waitUntil(
        async () =>
          isDeepStrictEqual(bare(await devices.read(0)), bare(await devices.read("hosted"))),
        (done) => done,
        `device 0 holding the deployment's document after a ${op}`,
        30_000,
      ).catch(async (error: unknown) => {
        throw new Error(
          `${String(error)}\n${JSON.stringify([bare(await devices.read("hosted")), bare(await devices.read(0))])}\n${devices.events[0]?.join("\n")}`,
        );
      });
    } finally {
      await devices.close();
    }
  }, settings(12));
}, 900_000);
