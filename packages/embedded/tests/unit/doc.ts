import { makeFunctionReference } from "convex/server";
import { ConvexError } from "convex/values";
import { LoroDoc } from "loro-crdt";
import type { CollaborativeDocument } from "../../src/crdt/doc";
import { describe, expect, test } from "vitest";

import type { EmbeddedClient, EmbeddedMutationSettlement, Watch } from "../../src/runtime/client";
import { docField, openDocument, type DocFieldCapability } from "../../src/crdt/doc";

// Loro stands in as a sample document while convex-crdt's own document is built. Embedded's
// runtime no longer names it: `CollaborativeDocument` is the whole contract src depends on.
const sampleDoc = () => new LoroDoc() as unknown as CollaborativeDocument & LoroDoc;

const capabilityRef = makeFunctionReference<
  "query",
  { id: string },
  DocFieldCapability<{ body?: string }>
>("documents:body");
const applyRef = makeFunctionReference<"mutation", { id: string; update: ArrayBuffer }, null>(
  "documents:bodyApply",
);

describe("Collaborative document handle", () => {
  test("persists local updates, imports watched snapshots, and replaces on rejection", async () => {
    let durable = sampleDoc();
    let persistNext = true;
    let watchListener: (() => void) | undefined;
    let settlementListener: ((settlement: EmbeddedMutationSettlement) => void) | undefined;
    const capability = () => docField("documents", "documents:1", "body", durable.toJSON());
    const client = {
      query: async () => capability(),
      ...authoring(async (_ref: unknown, args: { update: ArrayBuffer }) => {
        if (persistNext) durable.import(new Uint8Array(args.update));
        return null;
      }),
      watchQuery: () =>
        ({
          localQueryLogs: () => undefined,
          localQueryResult: () => capability(),
          onUpdate: (listener: () => void) => {
            watchListener = listener;
            return () => {
              watchListener = undefined;
            };
          },
        }) satisfies Watch<DocFieldCapability<{ body?: string }>>,
      subscribeToMutationSettlements: (
        listener: (settlement: EmbeddedMutationSettlement) => void,
      ) => {
        settlementListener = listener;
        return () => {
          settlementListener = undefined;
        };
      },
    } as unknown as EmbeddedClient;

    const handle = await openDocument(
      client,
      {
        apply: applyRef,
        args: { id: "documents:1" },
        capability: capabilityRef,
        create: () => sampleDoc(),
      },
      async () => {
        const bytes = durable.export({ mode: "snapshot" });
        return bytes.buffer.slice(
          bytes.byteOffset,
          bytes.byteOffset + bytes.byteLength,
        ) as ArrayBuffer;
      },
    );

    handle.doc.getText("body").insert(0, "local");
    handle.doc.commit();
    await handle.flush();
    expect(durable.toJSON()).toEqual({ body: "local" });

    const remote = sampleDoc();
    remote.import(durable.export({ mode: "snapshot" }));
    remote.getText("body").insert(5, " remote");
    remote.commit();
    durable = remote;
    watchListener?.();
    await drainMicrotasks();
    expect(handle.value()).toEqual({ body: "local remote" });

    persistNext = false;
    handle.doc.getText("body").insert(12, " rejected");
    handle.doc.commit();
    await handle.flush();
    expect(handle.value()).toEqual({ body: "local remote rejected" });

    const prior = handle.doc;
    settlementListener?.({
      code: "EMBEDDED_REJECTED",
      functionName: "documents:bodyApply",
      mutationId: "mutation:1",
      outcome: "rejected",
      retainedRevisions: [],
    });
    await drainMicrotasks();
    expect(handle.doc).not.toBe(prior);
    expect(handle.value()).toEqual({ body: "local remote" });

    await handle.close();
  });

  test("settles a terminal status when no durable snapshot remains to rebind to", async () => {
    const durable = sampleDoc();
    let snapshotExists = true;
    let settlementListener: ((settlement: EmbeddedMutationSettlement) => void) | undefined;
    const capability = () => docField("documents", "documents:1", "body", durable.toJSON());
    const client = {
      query: async () => capability(),
      ...authoring(async (_ref: unknown, args: { update: ArrayBuffer }) => {
        durable.import(new Uint8Array(args.update));
        return null;
      }),
      watchQuery: () =>
        ({
          localQueryLogs: () => undefined,
          localQueryResult: () => capability(),
          onUpdate: () => () => undefined,
        }) satisfies Watch<DocFieldCapability<{ body?: string }>>,
      subscribeToMutationSettlements: (
        listener: (settlement: EmbeddedMutationSettlement) => void,
      ) => {
        settlementListener = listener;
        return () => {
          settlementListener = undefined;
        };
      },
    } as unknown as EmbeddedClient;

    const handle = await openDocument(
      client,
      {
        apply: applyRef,
        args: { id: "documents:1" },
        capability: capabilityRef,
        create: () => sampleDoc(),
      },
      async () => {
        if (!snapshotExists) return undefined;
        const bytes = durable.export({ mode: "snapshot" });
        return bytes.buffer.slice(
          bytes.byteOffset,
          bytes.byteOffset + bytes.byteLength,
        ) as ArrayBuffer;
      },
    );
    const statuses: string[] = [];
    handle.onStatus((status) => statuses.push(status.state));

    handle.doc.getText("body").insert(0, "local");
    handle.doc.commit();
    await handle.flush();

    snapshotExists = false;
    settlementListener?.({
      code: "EMBEDDED_REJECTED",
      functionName: "documents:bodyApply",
      mutationId: "mutation:1",
      outcome: "rejected",
      retainedRevisions: [],
    });
    await drainMicrotasks();

    expect(statuses.at(-1)).not.toBe("rebind");
    expect(statuses.at(-1)).toBe("error");
    await handle.close();
  });

  test("re-offers text typed while the runtime was unreachable once it is readable again", async () => {
    const durable = sampleDoc();
    let reachable = true;
    let watchListener: (() => void) | undefined;
    const capability = () => docField("documents", "documents:1", "body", durable.toJSON());
    const suspended = () => new Error("ConvexEmbeddedClient browser runtime is suspended.");
    const client = {
      query: async () => capability(),
      ...authoring(async (_ref: unknown, args: { update: ArrayBuffer }) => {
        if (!reachable) throw suspended();
        durable.import(new Uint8Array(args.update));
        return null;
      }),
      watchQuery: () =>
        ({
          localQueryLogs: () => undefined,
          localQueryResult: () => capability(),
          onUpdate: (listener: () => void) => {
            watchListener = listener;
            return () => {
              watchListener = undefined;
            };
          },
        }) satisfies Watch<DocFieldCapability<{ body?: string }>>,
      subscribeToMutationSettlements: () => () => undefined,
    } as unknown as EmbeddedClient;

    const handle = await openDocument(
      client,
      {
        apply: applyRef,
        args: { id: "documents:1" },
        capability: capabilityRef,
        create: () => sampleDoc(),
      },
      async () => {
        if (!reachable) throw suspended();
        const bytes = durable.export({ mode: "snapshot" });
        return bytes.buffer.slice(
          bytes.byteOffset,
          bytes.byteOffset + bytes.byteLength,
        ) as ArrayBuffer;
      },
    );
    const authored = handle.doc;
    const documents: LoroDoc[] = [];
    handle.onDocument((next) => documents.push(next));

    reachable = false;
    handle.doc.getText("body").insert(0, "typed while hidden");
    handle.doc.commit();
    await expect(handle.flush()).rejects.toThrow("suspended");
    await drainMicrotasks();
    // Nothing reached the store, so nothing refused the text and the session keeps it.
    expect(handle.doc).toBe(authored);
    expect(documents).toEqual([authored]);
    expect(handle.value()).toEqual({ body: "typed while hidden" });
    expect(durable.toJSON()).toEqual({});

    reachable = true;
    watchListener?.();
    await drainMicrotasks();
    expect(durable.toJSON()).toEqual({ body: "typed while hidden" });
    expect(handle.doc).toBe(authored);

    await handle.close();
  });

  test("rewinds only for a re-offer the store answered, never for one it failed to deliver", async () => {
    const durable = sampleDoc();
    let refuse: Error | undefined;
    const capability = () => docField("documents", "documents:1", "body", durable.toJSON());
    const client = {
      query: async () => capability(),
      ...authoring(async (_ref: unknown, args: { update: ArrayBuffer }) => {
        if (refuse) throw refuse;
        durable.import(new Uint8Array(args.update));
        return null;
      }),
      watchQuery: () =>
        ({
          localQueryLogs: () => undefined,
          localQueryResult: () => capability(),
          onUpdate: () => () => undefined,
        }) satisfies Watch<DocFieldCapability<{ body?: string }>>,
      subscribeToMutationSettlements: () => () => undefined,
    } as unknown as EmbeddedClient;

    const handle = await openDocument(
      client,
      {
        apply: applyRef,
        args: { id: "documents:1" },
        capability: capabilityRef,
        create: () => sampleDoc(),
      },
      async () => {
        const bytes = durable.export({ mode: "snapshot" });
        return bytes.buffer.slice(
          bytes.byteOffset,
          bytes.byteOffset + bytes.byteLength,
        ) as ArrayBuffer;
      },
    );
    handle.doc.getText("body").insert(0, "kept");
    handle.doc.commit();
    await handle.flush();
    const authored = handle.doc;
    const documents: LoroDoc[] = [];
    handle.onDocument((next) => documents.push(next));

    // A bare `Error` on the write and again on the re-offer. It is the shape a terminated worker,
    // a dropped transport, and a crashed handler all arrive as, so it names no verdict.
    refuse = new Error("ConvexEmbeddedClient worker was terminated during page teardown.");
    handle.doc.getText("body").insert(4, " unanswered");
    handle.doc.commit();
    await expect(handle.flush()).rejects.toThrow("terminated");
    await drainMicrotasks();
    expect(handle.doc).toBe(authored);
    expect(documents).toEqual([authored]);
    expect(handle.value()).toEqual({ body: "kept unanswered" });

    // The same two failures, now carrying the value application code raises as its own answer.
    refuse = new ConvexError("Editing this document is not authorized.");
    handle.doc.getText("body").insert(0, "refused ");
    handle.doc.commit();
    await expect(handle.flush()).rejects.toThrow("not authorized");
    await drainMicrotasks();
    expect(handle.doc).not.toBe(authored);
    expect(documents.at(-1)).toBe(handle.doc);
    expect(handle.value()).toEqual({ body: "kept" });

    refuse = undefined;
    await handle.close();
  });

  test("refuses to infer causal structure from a nonempty first-touch projection", async () => {
    const client = {
      query: async () => docField("documents", "documents:1", "body", { body: "plain" }),
    } as unknown as EmbeddedClient;
    await expect(
      openDocument(
        client,
        {
          apply: applyRef,
          args: { id: "documents:1" },
          capability: capabilityRef,
          create: () => sampleDoc(),
        },
        async () => undefined,
      ),
    ).rejects.toThrow("first-touch e.doc field");
  });
});

/**
 * The stub client's replicated write path.
 *
 * The real client allocates a replication mutation id for every replicated mutation and reports it
 * before the call resolves, and a handle uses that id to tell a settlement for its own write from
 * one for a write another caller made through the same function. A stub without it would be more
 * permissive than the client it stands in for.
 */
function authoring<Args>(mutation: (reference: unknown, args: Args) => Promise<unknown>): {
  mutation: (reference: unknown, args: Args) => Promise<unknown>;
  mutationAuthored: (
    reference: unknown,
    args: Args,
    onAuthored: (mutationId: string) => void,
  ) => Promise<unknown>;
} {
  let authored = 0;
  return {
    mutation,
    mutationAuthored: async (reference, args, onAuthored) => {
      authored += 1;
      onAuthored(`mutation:${authored}`);
      return await mutation(reference, args);
    },
  };
}

async function drainMicrotasks(): Promise<void> {
  for (let index = 0; index < 8; index += 1) await Promise.resolve();
}
