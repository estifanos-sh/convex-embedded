/**
 * The repair path a document handle takes when a write did not land, held to the one rule that governs
 * it: authored text is never discarded on anything short of a verdict about that text.
 *
 * @remarks
 * Every case here is a way the handle could drop a user's characters while reporting nothing — a
 * repair abandoned by teardown, a retry token spent on a failure that answered nothing, and a
 * refusal belonging to somebody else's write. `client.mutation` is local-first, so a write that
 * rejected never reached local storage either: the operations it carried exist only in the
 * in-memory session, and a handle that closes or rewinds without re-offering them destroys the
 * only copy. The faults here persist until the test lifts them, because a fault that can only
 * happen once cannot reach the second decision.
 */
import { makeFunctionReference } from "convex/server";
import { LoroDoc } from "loro-crdt";
import type { CollaborativeDocument } from "../../src/crdt/doc";
import { describe, expect, test } from "vitest";

import type { EmbeddedClient, EmbeddedMutationSettlement, Watch } from "../../src/runtime/client";
import { docField, openDocument, type DocFieldCapability } from "../../src/crdt/doc";

// Loro stands in as a sample document while convex-crdt's own document is built. Embedded's
// runtime no longer names it: `CollaborativeDocument` is the whole contract src depends on.
const sampleDoc = () => new LoroDoc() as unknown as CollaborativeDocument & LoroDoc;

type Projection = { body?: string };

const capabilityRef = makeFunctionReference<
  "query",
  { id: string },
  DocFieldCapability<Projection>
>("documents:body");
const applyRef = makeFunctionReference<"mutation", { id: string; update: ArrayBuffer }, null>(
  "documents:bodyApply",
);

describe("Loro repair", () => {
  test("close runs the repair a failed write enqueued instead of abandoning it", async () => {
    const durable = sampleDoc();
    let blocked = false;
    let reads = 0;
    let openGate: (() => void) | undefined;
    let gate: Promise<void> | undefined;
    const client = stubClient({
      capability: () => docField("documents", "documents:1", "body", durable.toJSON()),
      apply: (update) => {
        if (blocked) throw new Error("ConvexEmbeddedClient browser runtime is suspended.");
        durable.import(new Uint8Array(update));
      },
    });
    const handle = await openDocument(client.client, options(), async () => {
      reads += 1;
      // Hold the repair inside its first pass so `close` overtakes it, which is the ordering the
      // editor produces: teardown runs while the repair a keystroke's failure enqueued is still
      // reading durable state.
      if (reads === 2 && gate) await gate;
      return snapshotOf(durable);
    });

    gate = new Promise((resolve) => {
      openGate = resolve;
    });
    blocked = true;
    handle.doc.getText("body").insert(0, "alpha");
    handle.doc.commit();
    await expect(handle.flush()).rejects.toThrow("suspended");
    await settle();

    // A second keystroke while the first repair is still reading: it moves the write epoch, so the
    // repair restarts its pass and consults `closed` a second time.
    handle.doc.getText("body").insert(5, "beta");
    handle.doc.commit();
    await settle();
    expect(durable.toJSON()).toEqual({});

    blocked = false;
    const closing = handle.close();
    await settle();
    openGate?.();
    await closing;

    expect(durable.toJSON()).toEqual({ body: "alphabeta" });
  });

  test("keeps the retry token when the re-offer it triggered never reached the store", async () => {
    const durable = sampleDoc();
    let mode: "unreachable" | "missing" | "ready" = "ready";
    const unreachable = (): Error =>
      new Error("ConvexEmbeddedClient browser runtime is suspended.");
    const client = stubClient({
      capability: () => docField("documents", "documents:1", "body", durable.toJSON()),
      apply: (update) => {
        if (mode === "unreachable") throw unreachable();
        durable.import(new Uint8Array(update));
      },
    });
    const handle = await openDocument(client.client, options(), async () => {
      if (mode === "unreachable") throw unreachable();
      // A field the local store cannot answer for yet — a runtime still starting, a generation
      // mid-swap. The watch handler tolerates it; the repair behind it throws.
      if (mode === "missing") return undefined;
      return snapshotOf(durable);
    });

    mode = "unreachable";
    handle.doc.getText("body").insert(0, "typed while hidden");
    handle.doc.commit();
    await expect(handle.flush()).rejects.toThrow("suspended");
    await settle();
    expect(durable.toJSON()).toEqual({});

    // The store answers again but the field does not, so the retry this watch fire triggers throws
    // without anything having refused the operations.
    mode = "missing";
    client.fireWatch();
    await settle();
    expect(handle.value()).toEqual({ body: "typed while hidden" });
    expect(durable.toJSON()).toEqual({});

    mode = "ready";
    client.fireWatch();
    await settle();

    expect(durable.toJSON()).toEqual({ body: "typed while hidden" });
    await handle.close();
  });

  test("rewinds only the handle whose own write a settlement refused", async () => {
    const rows = new Map([
      ["documents:1", sampleDoc()],
      ["documents:2", sampleDoc()],
    ]);
    const authoredFor = new Map<string, string>();
    const client = stubClient({
      capability: (id) => docField("documents", id, "body", rows.get(id)!.toJSON()),
      apply: (update, id) => {
        rows.get(id)!.import(new Uint8Array(update));
      },
      onAuthored: (mutationId, id) => authoredFor.set(id, mutationId),
    });
    const refused = await openDocument(client.client, options("documents:1"), async () =>
      snapshotOf(rows.get("documents:1")!),
    );
    const bystander = await openDocument(client.client, options("documents:2"), async () =>
      snapshotOf(rows.get("documents:2")!),
    );
    const bystanderStatuses: string[] = [];
    bystander.onStatus((status) => bystanderStatuses.push(status.state));

    refused.doc.getText("body").insert(0, "refused text");
    refused.doc.commit();
    await refused.flush();
    bystander.doc.getText("body").insert(0, "untouched text");
    bystander.doc.commit();
    await bystander.flush();

    const bystanderDoc = bystander.doc;
    client.settle({
      code: "EMBEDDED_REJECTED",
      functionName: "documents:bodyApply",
      mutationId: authoredFor.get("documents:1")!,
      outcome: "rejected",
      retainedRevisions: [],
    });
    await settle();

    // The refusal named one write. The other handle's writer was never refused, so its session —
    // the only place its uncommitted operations live — must still be the one the editor holds.
    expect(bystander.doc).toBe(bystanderDoc);
    expect(bystanderStatuses).not.toContain("rebind");
    expect(bystander.value()).toEqual({ body: "untouched text" });
    expect(refused.doc).not.toBe(bystanderDoc);

    await refused.close();
    await bystander.close();
  });
});

function options(id = "documents:1") {
  return {
    apply: applyRef,
    args: { id },
    capability: capabilityRef,
    create: () => sampleDoc(),
  };
}

function snapshotOf(doc: LoroDoc): ArrayBuffer {
  const bytes = doc.export({ mode: "snapshot" });
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}

interface StubOptions {
  capability: (id: string) => DocFieldCapability<Projection>;
  apply: (update: ArrayBuffer, id: string) => void;
  onAuthored?: (mutationId: string, id: string) => void;
}

/**
 * A client that behaves like the real one on the two channels this file is about: it allocates a
 * replication mutation id for every replicated write and reports it, and it fans one settlement out
 * to every subscriber, because the settlement channel is client-wide.
 */
function stubClient(stub: StubOptions): {
  client: EmbeddedClient;
  fireWatch: () => void;
  settle: (settlement: EmbeddedMutationSettlement) => void;
} {
  const settlementListeners = new Set<(settlement: EmbeddedMutationSettlement) => void>();
  const watchListeners = new Set<() => void>();
  let authored = 0;
  const apply = async (args: { id: string; update: ArrayBuffer }): Promise<null> => {
    stub.apply(args.update, args.id);
    return null;
  };
  const client = {
    query: async (_reference: unknown, args: { id: string }) => stub.capability(args.id),
    mutation: async (_reference: unknown, args: { id: string; update: ArrayBuffer }) =>
      await apply(args),
    mutationAuthored: async (
      _reference: unknown,
      args: { id: string; update: ArrayBuffer },
      onAuthored: (mutationId: string) => void,
    ) => {
      authored += 1;
      const mutationId = `mutation:${authored}`;
      onAuthored(mutationId);
      stub.onAuthored?.(mutationId, args.id);
      return await apply(args);
    },
    watchQuery: (_reference: unknown, args: { id: string }) =>
      ({
        localQueryLogs: () => undefined,
        localQueryResult: () => stub.capability(args.id),
        onUpdate: (listener: () => void) => {
          watchListeners.add(listener);
          return () => watchListeners.delete(listener);
        },
      }) satisfies Watch<DocFieldCapability<Projection>>,
    subscribeToMutationSettlements: (
      listener: (settlement: EmbeddedMutationSettlement) => void,
    ) => {
      settlementListeners.add(listener);
      return () => settlementListeners.delete(listener);
    },
  } as unknown as EmbeddedClient;
  return {
    client,
    fireWatch: () => {
      for (const listener of watchListeners) listener();
    },
    settle: (settlement) => {
      for (const listener of settlementListeners) listener(settlement);
    },
  };
}

async function settle(): Promise<void> {
  for (let index = 0; index < 64; index += 1) await Promise.resolve();
}
