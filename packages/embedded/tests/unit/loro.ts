import { makeFunctionReference } from "convex/server";
import { LoroDoc } from "loro-crdt";
import { describe, expect, test } from "vite-plus/test";

import type { EmbeddedClient, EmbeddedMutationSettlement, Watch } from "../../src/client";
import { loroField, openLoroDocument, type LoroFieldCapability } from "../../src/loro";

const capabilityRef = makeFunctionReference<
  "query",
  { id: string },
  LoroFieldCapability<{ body?: string }>
>("documents:body");
const applyRef = makeFunctionReference<
  "mutation",
  { id: string; update: ArrayBuffer; projection: { body?: string } },
  null
>("documents:bodyApply");

describe("Loro document handle", () => {
  test("persists local updates, imports watched snapshots, and replaces on rejection", async () => {
    let durable = new LoroDoc();
    let persistNext = true;
    let watchListener: (() => void) | undefined;
    let settlementListener: ((settlement: EmbeddedMutationSettlement) => void) | undefined;
    const capability = () => loroField("documents", "documents:1", "body", durable.toJSON());
    const client = {
      query: async () => capability(),
      mutation: async (_ref: unknown, args: { update: ArrayBuffer }) => {
        if (persistNext) durable.import(new Uint8Array(args.update));
        return null;
      },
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
        }) satisfies Watch<LoroFieldCapability<{ body?: string }>>,
      subscribeToMutationSettlements: (
        listener: (settlement: EmbeddedMutationSettlement) => void,
      ) => {
        settlementListener = listener;
        return () => {
          settlementListener = undefined;
        };
      },
    } as unknown as EmbeddedClient;

    const handle = await openLoroDocument(
      client,
      {
        apply: applyRef,
        args: { id: "documents:1" },
        capability: capabilityRef,
        create: () => new LoroDoc(),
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

    const remote = new LoroDoc();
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

  test("refuses to infer causal structure from a nonempty first-touch projection", async () => {
    const client = {
      query: async () => loroField("documents", "documents:1", "body", { body: "plain" }),
    } as unknown as EmbeddedClient;
    await expect(
      openLoroDocument(
        client,
        {
          apply: applyRef,
          args: { id: "documents:1" },
          capability: capabilityRef,
          create: () => new LoroDoc(),
        },
        async () => undefined,
      ),
    ).rejects.toThrow("first-touch e.loro field");
  });
});

async function drainMicrotasks(): Promise<void> {
  for (let index = 0; index < 8; index += 1) await Promise.resolve();
}
