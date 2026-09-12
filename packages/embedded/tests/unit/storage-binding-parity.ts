import { readFileSync } from "node:fs";

import { describe, expect, test } from "vitest";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { StoreAdapter, type StoreBinding } from "../../src/storage/binding";
import { decode } from "../../src/runtime/codec";
import type { NativeFieldSurface, NativeVisibilityGroup } from "../../src/storage/types";
import { validateStorageArtifact } from "../../src/storage/artifact";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";

const corpus = JSON.parse(
  readFileSync(new URL("../../../../protocol/storage/binding.json", import.meta.url), "utf8"),
) as any;

function hydrate(value: any): any {
  if (Array.isArray(value)) return value.map(hydrate);
  if (!value || typeof value !== "object") return value;
  if (typeof value.$bytes === "string") return Uint8Array.from(Buffer.from(value.$bytes, "base64"));
  if (typeof value.$bigint === "string") return BigInt(value.$bigint);
  if (typeof value.$float === "string") {
    const hex = /^[0-9a-f]{16}$/i.test(value.$float);
    const bytes = Buffer.from(value.$float, hex ? "hex" : "base64");
    return new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getFloat64(0, !hex);
  }
  return Object.fromEntries(Object.entries(value).map(([key, child]) => [key, hydrate(child)]));
}

function taggedValue(value: Record<string, unknown>): unknown {
  if (value.text !== undefined) return value.text;
  if (value.int !== undefined) return BigInt(value.int as string);
  if (value.real !== undefined) return hydrate(value.real);
  if (value.bool !== undefined) return value.bool;
  if (value.undef === true) return undefined;
  return null;
}

function adapter(inner: Partial<StoreBinding & NativeFieldSurface>): StoreAdapter {
  return new StoreAdapter(inner as unknown as StoreBinding);
}

describe("storage binding parity corpus", () => {
  test("pins the contracts that both Node and WASM artifacts export", () => {
    expect(corpus.bindingContractId).toBe(CURRENT_STORAGE_BINDING_CONTRACT_ID);
    expect(corpus.wireContractId).toBe(CURRENT_WIRE_CONTRACT_ID);
    expect(() =>
      validateStorageArtifact(
        {
          Store: { open: () => undefined },
          bindingContractId: () => "sha256:stale",
          contractId: () => corpus.wireContractId,
        },
        "corpus",
      ),
    ).toThrow(
      `storage artifact binding contract mismatch at corpus: expected ${CURRENT_STORAGE_BINDING_CONTRACT_ID}, got sha256:stale`,
    );
  });

  test("uses the production adapter for schema, commit values, and CRDT reads", async () => {
    let captured: Parameters<StoreBinding["commit"]>[0] | undefined;
    let setupSchema: Parameters<StoreBinding["setup"]>[0] | undefined;
    const binding = adapter({
      clear: async () => undefined,
      clockRead: () => 1,
      close: async () => undefined,
      setup: async (schema) => {
        setupSchema = schema;
      },
      commit: async (batch) => {
        captured = batch;
        return hydrate(corpus.commit.result);
      },
      crdtManifestRead: async () => hydrate(corpus.crdt.manifest),
      crdtEffectRead: async () => hydrate(corpus.crdt.effect),
      crdtEffectPageRead: async () => ({
        entries: [hydrate(corpus.crdt.effect)],
        cursor: null,
        isDone: true,
      }),
      crdtMaterializeRead: async () => hydrate(corpus.crdt.materialization),
    });
    await binding.setup(corpus.schema);
    expect(setupSchema).toEqual(corpus.schema);
    const write = corpus.commit.batch.docWrites[0];
    const commit = await binding.commit({
      docWrites: [
        {
          table: write.table,
          id: write.id,
          data: hydrate(JSON.parse(write.data)),
          cols: write.cols.map((column: any) => [column.name, taggedValue(column)]),
          creationTime: write.creationTime,
        },
      ],
      deletes: [],
      crdtOps: corpus.commit.batch.crdtOps.map((op: Record<string, unknown>) => {
        const { seedJson, ...operation } = hydrate(op);
        return {
          ...operation,
          seed: decode(seedJson as string),
          update: hydrate(op.update),
        };
      }),
      crdtRestores: corpus.commit.batch.crdtRestores.map((restore: unknown) => hydrate(restore)),
    } as Parameters<StoreAdapter["commit"]>[0]);
    expect(captured!.docWrites[0].cols).toMatchObject([
      { name: "rank", int: "9007199254740993" },
      { name: "negativeZero", real: -0 },
      { name: "missing", undef: true },
      { name: "null" },
    ]);
    expect(Object.is(captured!.docWrites[0].cols[1].real, -0)).toBe(true);
    expect(JSON.parse(captured!.docWrites[0].data)).toMatchObject(corpus.commit.encodedData);
    expect(captured!.crdtOps![0]!).toMatchObject({ seedJson: '"before"' });
    expect(commit).toMatchObject({ changedTables: ["documents"], commitSeq: 2, commitTs: 2n });
    expect(commit.crdtOps?.[0]).toMatchObject({
      actorId: "00000000000000000000000000000001",
      effectId: "effect:1",
      payload: "AQID",
    });

    await expect(
      binding.crdt.manifest.read("documents", "documents:1", "body"),
    ).resolves.toMatchObject({
      epoch: 2,
      frontier: Uint8Array.from([1, 2]),
    });
    await expect(
      binding.crdt.effect.read("documents", "documents:1", "body", "effect:1"),
    ).resolves.toMatchObject({
      effectId: "effect:1",
      createdTime: 3,
      bytes: Uint8Array.from([1, 2, 3]),
    });
    const [materialized] = await binding.crdt.materialize.read("documents", "documents:1");
    expect(materialized).toMatchObject({ field: "body", hash: "materialized:1" });
    expect(materialized.bytes).toBeInstanceOf(ArrayBuffer);
    expect(new Uint8Array(materialized.bytes)).toEqual(Uint8Array.from([1, 2]));
  });

  test.each([
    [
      "a removed peerId field",
      (op: Record<string, unknown>) => {
        const actorId = op.actorId;
        delete op.actorId;
        op.peerId = actorId;
      },
    ],
    [
      "a numeric actorId",
      (op: Record<string, unknown>) => {
        op.actorId = "1";
      },
    ],
    [
      "an uppercase actorId",
      (op: Record<string, unknown>) => {
        op.actorId = "AABBCCDDEEFF00112233445566778899";
      },
    ],
    [
      "a zero actorId",
      (op: Record<string, unknown>) => {
        op.actorId = "00000000000000000000000000000000";
      },
    ],
  ])("rejects %s from a native binding", async (_name, mutate) => {
    const result = hydrate(corpus.commit.result);
    mutate(result.crdtOps[0]);
    const binding = adapter({
      clear: async () => undefined,
      clockRead: () => 1,
      close: async () => undefined,
      setup: async () => undefined,
      commit: async () => result,
    });
    await expect(binding.commit({ deletes: [], docWrites: [] })).rejects.toThrow(
      "CRDT wire operation actorId must be a nonzero lowercase 32-hex string",
    );
  });

  test("preserves the native author, refusal, and change operations shared by Node and WASM", async () => {
    let authored: unknown;
    const execution = {
      groupId: hydrate(corpus.crdt.refusal.id),
      result: null,
      update: new Uint8Array(),
    };
    const binding = adapter({
      clear: async () => undefined,
      clockRead: () => 1,
      close: async () => undefined,
      setup: async () => undefined,
      crdtManifestRead: async () => undefined,
      crdtMaterializeRead: async () => [],
      crdtMaterializedRead: async () => undefined,
      crdtFieldHasPending: async () => false,
      crdtFieldAuthorExecute: (request, plan) => {
        authored = request;
        expect(plan).toBe('{"commands":[],"result":{"type":"null"}}');
        return Promise.resolve(execution);
      },
      crdtFieldVisibilityEncode: async () => ({}) as NativeVisibilityGroup,
      crdtRefusalCount: async () => 1n,
      crdtRefusalGet: async () => hydrate(corpus.crdt.refusal),
      crdtRefusalList: async () => ({
        page: [hydrate(corpus.crdt.refusal)],
        isDone: true,
        continueCursor: "cursor:1",
      }),
      crdtRefusalRemove: async () => false,
      crdtChangeList: async () => corpus.crdt.changePage,
    });
    const native = binding.nativeField!;
    await expect(
      native.crdtFieldAuthorExecute!(
        corpus.crdt.author,
        '{"commands":[],"result":{"type":"null"}}',
      ),
    ).resolves.toBe(execution);
    expect(authored).toEqual(corpus.crdt.author);
    await expect(
      native.crdtRefusalGet!({
        table: "documents",
        rowId: "documents:1",
        field: "body",
        id: hydrate(corpus.crdt.refusal.id),
      }),
    ).resolves.toMatchObject(hydrate(corpus.crdt.refusal));
    await expect(
      native.crdtChangeList!({ table: "documents", rowId: "documents:1", field: "body", limit: 1 }),
    ).resolves.toEqual(corpus.crdt.changePage);
    await expect(
      native.crdtRefusalRemove!({
        table: "documents",
        rowId: "documents:1",
        field: "body",
        id: hydrate(corpus.crdt.refusal.id),
      }),
    ).resolves.toBe(false);
  });
});
