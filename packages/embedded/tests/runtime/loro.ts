import { rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { makeFunctionReference } from "convex/server";
import { ConvexError, v, type Infer } from "convex/values";
import { LoroDoc } from "loro-crdt";
import {
  createNodeFromLoroObj,
  updateLoroToPmState,
  type LoroDocType,
  type LoroNodeMapping,
} from "loro-prosemirror";
import { Schema } from "prosemirror-model";
import { EditorState } from "prosemirror-state";
import { describe, expect, test } from "vitest";

import type { EmbeddedClient } from "../../src/runtime/client";
import { loroField, type LoroDocumentStatus, type LoroFieldCapability } from "../../src/crdt/loro";
import { createConvexEmbeddedClientForTest } from "../../src/node/client";
import { defineFunctions } from "../../src/runtime/functions";
import {
  defineEmbeddedSchema,
  replicatedTable,
  type ReplicatedDataModel,
} from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { getTimerTime } from "../../src/lib/time";
import { nativeModule } from "../testkit/native";

const bodyProjection = v.record(v.string(), v.any());
const narrowProjection = v.object({ pm: v.optional(v.any()) });
const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.loro(bodyProjection),
    title: v.string(),
  }).index("by_title", ["title"]),
  notes: replicatedTable({
    body: e.loro(narrowProjection),
    title: v.string(),
  }),
});
type DataModel = ReplicatedDataModel<typeof schema>;
const { mutation, query } = defineFunctions<DataModel>().replicated;

type Projection = Infer<typeof bodyProjection>;

const documents = {
  create: mutation({
    args: { title: v.string() },
    handler: (ctx, args) => ctx.db.insert("documents", { body: {}, title: args.title }),
  }),
  body: query({
    args: { id: v.id("documents") },
    returns: v.any(),
    handler: async (ctx, args) => {
      const row = await ctx.db.get("documents", args.id);
      if (row === null) throw new Error("Document not found.");
      return loroField("documents", args.id, "body", row.body);
    },
  }),
  bodyApply: mutation({
    args: { id: v.id("documents"), update: v.bytes() },
    returns: v.null(),
    handler: async (ctx, args) => {
      await ctx.db.loro.apply("documents", args.id, "body", { update: args.update });
      // Read-your-writes: the projection this reads is derived from the field's own causal state,
      // not carried by the caller, so authorization sees exactly what the write will make durable.
      const row = await ctx.db.get("documents", args.id);
      const body = row?.body.body;
      if (typeof body === "string" && body.includes("!")) {
        // A refusal an application raises deliberately is a `ConvexError`; a bare `Error` out of a
        // handler is a crash, and is indistinguishable from the worker dying mid-write.
        throw new ConvexError("Editing this document is not authorized.");
      }
      return null;
    },
  }),
  get: query({
    args: { id: v.id("documents") },
    returns: v.any(),
    handler: (ctx, args) => ctx.db.get("documents", args.id),
  }),
  createNote: mutation({
    args: { title: v.string() },
    handler: (ctx, args) => ctx.db.insert("notes", { body: {}, title: args.title }),
  }),
  noteBody: query({
    args: { id: v.id("notes") },
    returns: v.any(),
    handler: async (ctx, args) => {
      const row = await ctx.db.get("notes", args.id);
      if (row === null) throw new Error("Note not found.");
      return loroField("notes", args.id, "body", row.body);
    },
  }),
  noteBodyApply: mutation({
    args: { id: v.id("notes"), update: v.bytes() },
    returns: v.null(),
    handler: async (ctx, args) => {
      await ctx.db.loro.apply("notes", args.id, "body", { update: args.update });
      return null;
    },
  }),
  remove: mutation({
    args: { id: v.id("documents") },
    returns: v.null(),
    handler: async (ctx, args) => {
      await ctx.db.delete("documents", args.id);
      return null;
    },
  }),
  // Stands in for the failures that reject a write without judging it: a terminated worker, a
  // suspended runtime, an indeterminate mutation. The update never reaches storage and the same
  // update is accepted on the next attempt.
  flakyBodyApply: mutation({
    args: { id: v.id("documents"), update: v.bytes() },
    returns: v.null(),
    handler: async (ctx, args) => {
      if (flakyApplyFailures > 0) {
        flakyApplyFailures -= 1;
        throw new Error("ConvexEmbeddedClient worker was terminated during page teardown.");
      }
      await ctx.db.loro.apply("documents", args.id, "body", { update: args.update });
      return null;
    },
  }),
};

let flakyApplyFailures = 0;

const create = makeFunctionReference<"mutation", { title: string }, string>("documents:create");
const capability = makeFunctionReference<"query", { id: string }, LoroFieldCapability<Projection>>(
  "documents:body",
);
const apply = makeFunctionReference<"mutation", { id: string; update: ArrayBuffer }, null>(
  "documents:bodyApply",
);
const remove = makeFunctionReference<"mutation", { id: string }, null>("documents:remove");
const flakyApply = makeFunctionReference<"mutation", { id: string; update: ArrayBuffer }, null>(
  "documents:flakyBodyApply",
);
const createNote = makeFunctionReference<"mutation", { title: string }, string>(
  "documents:createNote",
);
const noteCapability = makeFunctionReference<
  "query",
  { id: string },
  LoroFieldCapability<Infer<typeof narrowProjection>>
>("documents:noteBody");
const noteApply = makeFunctionReference<"mutation", { id: string; update: ArrayBuffer }, null>(
  "documents:noteBodyApply",
);
const get = makeFunctionReference<
  "query",
  { id: string },
  { body: Projection; title: string } | null
>("documents:get");

const editorSchema = new Schema({
  nodes: {
    doc: { content: "block+" },
    paragraph: { content: "inline*", group: "block" },
    text: { group: "inline" },
  },
});

interface Device {
  client: EmbeddedClient;
  close(): Promise<void>;
  reopen(): Promise<EmbeddedClient>;
}

async function openDevice(name: string): Promise<Device> {
  const path = join(tmpdir(), `convex-embedded-loro-${name}-${crypto.randomUUID()}.sqlite3`);
  const options = { modules: { documents }, path, schema };
  let client = createConvexEmbeddedClientForTest(options, nativeModule());
  await client.open();
  return {
    get client() {
      return client;
    },
    close: async () => {
      await client.close();
      rmSync(path, { force: true });
    },
    reopen: async () => {
      await client.close();
      client = createConvexEmbeddedClientForTest(options, nativeModule());
      await client.open();
      return client;
    },
  } as Device;
}

describe("structural Loro documents against the local runtime", () => {
  test("authors, durably persists, and rehydrates a structural document", async () => {
    const device = await openDevice("durable");
    try {
      const id = await device.client.mutation(create, { title: "first" });
      const handle = await device.client.loro({
        apply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      expect(handle.value()).toEqual({});

      handle.doc.getText("body").insert(0, "hello");
      handle.doc.getMap("meta").set("kind", "note");
      handle.doc.commit();
      await handle.flush();

      expect(handle.value()).toEqual({ body: "hello", meta: { kind: "note" } });
      expect(await device.client.query(get, { id })).toMatchObject({
        body: { body: "hello", meta: { kind: "note" } },
        title: "first",
      });
      await handle.close();

      const reopened = await device.reopen();
      expect(await reopened.query(get, { id })).toMatchObject({
        body: { body: "hello", meta: { kind: "note" } },
      });
      const second = await reopened.loro({
        apply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      expect(second.value()).toEqual({ body: "hello", meta: { kind: "note" } });
      second.doc.getText("body").insert(5, " world");
      second.doc.commit();
      await second.flush();
      expect(await reopened.query(get, { id })).toMatchObject({
        body: { body: "hello world", meta: { kind: "note" } },
      });
      await second.close();
    } finally {
      await device.close();
    }
  });

  test("fences durability on flush without an explicit commit", async () => {
    const device = await openDevice("fence");
    try {
      const id = await device.client.mutation(create, { title: "fence" });
      const handle = await device.client.loro({
        apply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      handle.doc.getText("body").insert(0, "uncommitted");
      await handle.flush();
      expect(await device.client.query(get, { id })).toMatchObject({
        body: { body: "uncommitted" },
      });
      const reopened = await device.reopen();
      expect(await reopened.query(get, { id })).toMatchObject({ body: { body: "uncommitted" } });
    } finally {
      await device.close();
    }
  });

  test("reports dirty while a local update is undurable and ready once it lands", async () => {
    const device = await openDevice("status");
    try {
      const id = await device.client.mutation(create, { title: "status" });
      const handle = await device.client.loro({
        apply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      const seen: string[] = [];
      const stop = handle.onStatus((status) => seen.push(status.state));
      handle.doc.getText("body").insert(0, "typing");
      handle.doc.commit();
      expect(seen).toEqual(["ready", "dirty"]);
      await handle.flush();
      expect(seen).toEqual(["ready", "dirty", "ready"]);
      stop();
      await handle.close();
    } finally {
      await device.close();
    }
  });

  test("imports a concurrent durable write on the same field into an open handle", async () => {
    const device = await openDevice("watch");
    try {
      const id = await device.client.mutation(create, { title: "watch" });
      const reader = await device.client.loro({
        apply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      const writer = await device.client.loro({
        apply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      writer.doc.getText("body").insert(0, "from the writer");
      writer.doc.commit();
      await writer.flush();
      await waitFor(() => (reader.value() as { body?: string }).body === "from the writer");
      expect(reader.value()).toEqual({ body: "from the writer" });
      await reader.close();
      await writer.close();
    } finally {
      await device.close();
    }
  });

  test("replaces the document identity when an authoritative write refuses the edit", async () => {
    const device = await openDevice("reject");
    try {
      const id = await device.client.mutation(create, { title: "reject" });
      const handle = await device.client.loro({
        apply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      handle.doc.getText("body").insert(0, "kept");
      handle.doc.commit();
      await handle.flush();

      const documents: LoroDoc[] = [];
      const stopDocuments = handle.onDocument((next) => documents.push(next));
      const statuses: string[] = [];
      const stopStatus = handle.onStatus((status) => statuses.push(status.state));
      const rejected = handle.doc;

      handle.doc.getText("body").insert(4, "!");
      handle.doc.commit();
      await expect(handle.flush()).rejects.toThrow("not authorized");

      await waitFor(() => documents.length > 1);
      expect(handle.doc).not.toBe(rejected);
      expect(handle.value()).toEqual({ body: "kept" });
      expect(statuses).toContain("error");
      expect(statuses).toContain("rebind");
      expect(await device.client.query(get, { id })).toMatchObject({ body: { body: "kept" } });

      handle.doc.getText("body").insert(4, " again");
      handle.doc.commit();
      await handle.flush();
      expect(await device.client.query(get, { id })).toMatchObject({
        body: { body: "kept again" },
      });
      stopDocuments();
      stopStatus();
      await handle.close();
    } finally {
      await device.close();
    }
  });

  test("rewinds a first-touch document whose very first write was refused", async () => {
    const device = await openDevice("first-touch-reject");
    try {
      const id = await device.client.mutation(create, { title: "first touch" });
      const handle = await device.client.loro({
        apply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      const documents: LoroDoc[] = [];
      const stopDocuments = handle.onDocument((next) => documents.push(next));
      const statuses: string[] = [];
      const stopStatus = handle.onStatus((status) => statuses.push(status.state));

      handle.doc.getText("body").insert(0, "refused!");
      handle.doc.commit();
      await expect(handle.flush()).rejects.toThrow("not authorized");

      await waitFor(() => documents.length > 1);
      expect(handle.value()).toEqual({});
      await waitFor(() => statuses.at(-1) === "ready");
      expect(statuses.at(-1)).toBe("ready");

      handle.doc.getText("body").insert(0, "allowed");
      handle.doc.commit();
      await handle.flush();
      expect(await device.client.query(get, { id })).toMatchObject({ body: { body: "allowed" } });
      stopDocuments();
      stopStatus();
      await handle.close();
    } finally {
      await device.close();
    }
  });

  test("keeps authored text when the row behind the field is deleted mid-edit", async () => {
    const device = await openDevice("vanished");
    try {
      const id = await device.client.mutation(create, { title: "vanished" });
      const handle = await device.client.loro({
        apply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      handle.doc.getText("body").insert(0, "kept");
      handle.doc.commit();
      await handle.flush();

      const statuses: LoroDocumentStatus[] = [];
      const stopStatus = handle.onStatus((status) => statuses.push(status));
      const documents: LoroDoc[] = [];
      const stopDocuments = handle.onDocument((next) => documents.push(next));
      await device.client.mutation(remove, { id });
      const authored = handle.doc;

      handle.doc.getText("body").insert(4, " orphan");
      handle.doc.commit();
      await expect(handle.flush()).rejects.toThrow();

      // `close` awaits the repair chain the failed write enqueued, so these assertions read a
      // settled handle rather than a moment at which a rewind happens not to have run yet.
      await handle.close().catch(() => undefined);

      // `loro.apply: document not found` is a bare `Error`, so it names no verdict this handle can
      // read. The write can never land, but the text stays reachable and reported rather than
      // deleted on the strength of a failure shaped exactly like a terminated worker.
      expect(authored.toJSON()).toEqual({ body: "kept orphan" });
      expect(documents).toEqual([authored]);
      expect(statuses.map((status) => status.state)).toContain("error");
      expect(statuses.some((status) => status.state === "rebind")).toBe(false);
      stopStatus();
      stopDocuments();
    } finally {
      await device.close();
    }
  });

  test("round-trips a ProseMirror document through the official Loro binding", async () => {
    const device = await openDevice("prosemirror");
    try {
      const id = await device.client.mutation(create, { title: "prosemirror" });
      const handle = await device.client.loro({
        apply,
        args: { id },
        capability,
        create: (): LoroDocType => new LoroDoc() as LoroDocType,
      });
      const editorState = EditorState.create({
        doc: editorSchema.node("doc", null, [
          editorSchema.node("paragraph", null, [editorSchema.text("Hello, editor.")]),
        ]),
        schema: editorSchema,
      });
      const mapping: LoroNodeMapping = new Map();
      updateLoroToPmState(handle.doc, mapping, editorState);
      await handle.flush();
      await handle.close();

      const reopened = await device.reopen();
      const rebound = await reopened.loro({
        apply,
        args: { id },
        capability,
        create: (): LoroDocType => new LoroDoc() as LoroDocType,
      });
      const node = createNodeFromLoroObj(editorSchema, rebound.doc.getMap("doc"), new Map());
      expect(node.toJSON()).toEqual(editorState.doc.toJSON());
      expect(Object.keys(rebound.value())).toContain("doc");
      await rebound.close();
    } finally {
      await device.close();
    }
  });

  test("refuses a root container the field's projection validator does not admit", async () => {
    const device = await openDevice("narrow-projection");
    try {
      const id = await device.client.mutation(createNote, { title: "narrow" });
      const handle = await device.client.loro({
        apply: noteApply,
        args: { id },
        capability: noteCapability,
        create: () => new LoroDoc(),
      });
      handle.doc.getText("prosemirrorWouldUseDoc").insert(0, "text");
      handle.doc.commit();
      await expect(handle.flush()).rejects.toThrow(/prosemirrorWouldUseDoc/);
      await handle.close().catch(() => undefined);
    } finally {
      await device.close();
    }
  });

  test("converges two live handles on one field, each under its own Loro peer", async () => {
    const device = await openDevice("two-sessions");
    try {
      const id = await device.client.mutation(create, { title: "shared" });
      const a = await device.client.loro({
        apply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      const b = await device.client.loro({
        apply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      // Two live documents on one device are two independent Loro sessions. Sharing a peer would
      // mint both edits under the same `(peer, counter)` and silently drop one of them.
      expect(a.doc.peerIdStr).not.toBe(b.doc.peerIdStr);

      a.doc.getMap("meta").set("a", "alpha");
      a.doc.commit();
      b.doc.getMap("meta").set("b", "beta");
      b.doc.commit();
      await Promise.all([a.flush(), b.flush()]);

      await waitFor(() => {
        const value = (a.value() as { meta?: Record<string, string> }).meta;
        return value?.a === "alpha" && value?.b === "beta";
      });
      expect(await device.client.query(get, { id })).toMatchObject({
        body: { meta: { a: "alpha", b: "beta" } },
      });
      await a.close();
      await b.close();

      const reopened = await device.reopen();
      expect(await reopened.query(get, { id })).toMatchObject({
        body: { meta: { a: "alpha", b: "beta" } },
      });
    } finally {
      await device.close();
    }
  });

  test("carries only the authored update to the authorized apply mutation", async () => {
    const device = await openDevice("wire-shape");
    try {
      const id = await device.client.mutation(create, { title: "wire" });
      const seen: Array<Record<string, unknown>> = [];
      const client = device.client;
      const observed = new Proxy(client, {
        get: (target, property, receiver) => {
          // A handle writes through the id-reporting path, so that is the one to observe; the plain
          // one is kept here so the proxy still stands in for the whole client.
          if (property !== "mutation" && property !== "mutationAuthored") {
            return Reflect.get(target, property, receiver);
          }
          return (reference: unknown, args: Record<string, unknown>, ...rest: unknown[]) => {
            seen.push(args);
            return (
              Reflect.get(target, property, receiver) as (
                r: unknown,
                a: unknown,
                ...tail: unknown[]
              ) => Promise<unknown>
            ).call(target, reference, args, ...rest);
          };
        },
      }) as EmbeddedClient;
      const handle = await observed.loro({
        apply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      handle.doc.getText("body").insert(0, "x");
      handle.doc.commit();
      await handle.flush();

      expect(seen).toHaveLength(1);
      expect(Object.keys(seen[0]!).sort()).toEqual(["id", "update"]);
      await handle.close();
    } finally {
      await device.close();
    }
  });

  test("keeps authored text when a write fails without the store refusing it", async () => {
    const device = await openDevice("transient");
    flakyApplyFailures = 0;
    try {
      const id = await device.client.mutation(create, { title: "transient" });
      const handle = await device.client.loro({
        apply: flakyApply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      handle.doc.getText("body").insert(0, "durable");
      handle.doc.commit();
      await handle.flush();

      const authored = handle.doc;
      const documents: LoroDoc[] = [];
      const stopDocuments = handle.onDocument((next) => documents.push(next));
      const statuses: string[] = [];
      const stopStatus = handle.onStatus((status) => statuses.push(status.state));

      flakyApplyFailures = 1;
      handle.doc.getText("body").insert(7, " and typed while the worker died");
      handle.doc.commit();
      await expect(handle.flush()).rejects.toThrow("terminated during page teardown");

      // Both a repair and a rewind settle back to `ready`; only their outcomes differ.
      await waitFor(() => statuses.indexOf("ready", statuses.indexOf("error")) !== -1);
      // Nothing refused the edit, so the session that authored it keeps its identity and its text.
      expect(handle.value()).toEqual({ body: "durable and typed while the worker died" });
      expect(await device.client.query(get, { id })).toMatchObject({
        body: { body: "durable and typed while the worker died" },
      });
      expect(handle.doc).toBe(authored);
      expect(documents).toEqual([authored]);

      handle.doc.getText("body").insert(0, "still writable: ");
      handle.doc.commit();
      await handle.flush();
      expect(await device.client.query(get, { id })).toMatchObject({
        body: { body: "still writable: durable and typed while the worker died" },
      });
      stopStatus();
      stopDocuments();
      await handle.close();
    } finally {
      flakyApplyFailures = 0;
      await device.close();
    }
  });

  test("keeps authored text when the write and its one re-offer both fail unanswered", async () => {
    const device = await openDevice("double-transient");
    flakyApplyFailures = 0;
    try {
      const id = await device.client.mutation(create, { title: "double transient" });
      const handle = await device.client.loro({
        apply: flakyApply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      handle.doc.getText("body").insert(0, "durable");
      handle.doc.commit();
      await handle.flush();

      const authored = handle.doc;
      const documents: LoroDoc[] = [];
      const stopDocuments = handle.onDocument((next) => documents.push(next));
      const statuses: string[] = [];
      const stopStatus = handle.onStatus((status) => statuses.push(status.state));

      // The worker dies during the write and again during the single re-offer. No store answered
      // either attempt, so nothing refused this text.
      flakyApplyFailures = 2;
      handle.doc.getText("body").insert(7, " and typed while the worker died twice");
      handle.doc.commit();
      await expect(handle.flush()).rejects.toThrow("terminated during page teardown");
      // The write reports the first failure and the re-offer reports the second, so a second
      // `error` is the fence that the re-offer has been made and has settled. A rewind would
      // report `rebind` and `ready` here instead, so this waits for the outcome under test rather
      // than for a moment at which a rewind happens not to have run yet.
      await waitFor(() => statuses.filter((state) => state === "error").length >= 2);
      expect(flakyApplyFailures).toBe(0);

      expect(handle.doc).toBe(authored);
      expect(documents).toEqual([authored]);
      expect(handle.value()).toEqual({ body: "durable and typed while the worker died twice" });

      // The operations the store never received are re-offered as soon as it accepts a write again.
      handle.doc.getText("body").insert(0, "recovered: ");
      handle.doc.commit();
      await handle.flush();
      await waitFor(async () => {
        const row = (await device.client.query(get, { id })) as { body: Projection } | null;
        const body = row?.body as { body?: string } | undefined;
        return body?.body === "recovered: durable and typed while the worker died twice";
      });
      expect(handle.doc).toBe(authored);
      expect(statuses).not.toContain("rebind");
      stopStatus();
      stopDocuments();
      await handle.close();
    } finally {
      flakyApplyFailures = 0;
      await device.close();
    }
  });

  test("hands the retiring session to status listeners before a refusal replaces it", async () => {
    const device = await openDevice("discarded");
    try {
      const id = await device.client.mutation(create, { title: "discarded" });
      const handle = await device.client.loro({
        apply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      handle.doc.getText("body").insert(0, "kept");
      handle.doc.commit();
      await handle.flush();

      const statuses: LoroDocumentStatus[] = [];
      const stopStatus = handle.onStatus((status) => statuses.push(status));
      const refused = handle.doc;
      handle.doc.getText("body").insert(4, "!");
      handle.doc.commit();
      await expect(handle.flush()).rejects.toThrow("not authorized");

      await waitFor(() => statuses.some((status) => status.state === "rebind"));
      const rebind = statuses.find((status) => status.state === "rebind");
      expect(rebind?.state).toBe("rebind");
      if (rebind?.state !== "rebind") throw new Error("unreachable");
      expect(rebind.discarded).toBe(refused);
      expect(rebind.discarded.toJSON()).toEqual({ body: "kept!" });
      expect(rebind.cause.message).toContain("not authorized");
      expect(handle.value()).toEqual({ body: "kept" });
      stopStatus();
      await handle.close();
    } finally {
      await device.close();
    }
  });

  test("returns an address and a change marker from the capability, never the document", async () => {
    const device = await openDevice("capability");
    try {
      const id = await device.client.mutation(create, { title: "capability" });
      const first = (await device.client.query(capability, {
        id,
      })) as unknown as Record<string, unknown>;
      expect(Object.keys(first).sort()).toEqual(["digest", "empty", "field", "rowId", "table"]);
      expect(first.empty).toBe(true);

      const handle = await device.client.loro({
        apply,
        args: { id },
        capability,
        create: () => new LoroDoc(),
      });
      handle.doc.getText("body").insert(0, "authored");
      handle.doc.commit();
      await handle.flush();

      const next = (await device.client.query(capability, {
        id,
      })) as unknown as Record<string, unknown>;
      expect(next.empty).toBe(false);
      expect(next.digest).not.toBe(first.digest);
      await handle.close();
    } finally {
      await device.close();
    }
  });
});

async function waitFor(
  condition: () => boolean | Promise<boolean>,
  timeoutMs = 5_000,
): Promise<void> {
  const deadline = getTimerTime() + timeoutMs;
  while (!(await condition())) {
    if (getTimerTime() > deadline) {
      throw new Error("Timed out waiting for a Loro handle condition.");
    }
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
}
