import { describe, expect, test } from "vitest";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import type { BindingCommitResult, StoreBinding } from "../../src/storage/binding";
import { decode } from "../../src/runtime/codec";
import type {
  ColValue,
  NativeFieldAuthorRequest,
  NativeFieldChangePage,
  NativeFieldToken,
  StoreSchema,
} from "../../src/storage/types";
import { fixture } from "../testkit/fixture";
import { adapter, native as nativeSurface } from "../testkit/native";
import { at, fields, first, forged, text } from "../testkit/value";
import { validateStorageArtifact } from "../../src/storage/artifact";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";

interface Column {
  name: string;
  text?: string;
  int?: string;
  real?: unknown;
  bool?: boolean;
  undef?: true;
}

const corpus = fixture<{
  bindingContractId: string;
  wireContractId: string;
  schema: StoreSchema;
  commit: {
    batch: {
      docWrites: Array<{
        table: string;
        id: string;
        data: string;
        cols: Column[];
        creationTime: number;
      }>;
      mergeOps: Array<Record<string, unknown>>;
      mergeRestores: unknown[];
    };
    encodedData: unknown;
    result: unknown;
  };
  merge: {
    manifest: unknown;
    effect: unknown;
    materialization: unknown;
    refusal: { id: unknown } & Record<string, unknown>;
    changePage: NativeFieldChangePage;
    author: NativeFieldAuthorRequest;
  };
}>("storage/binding.json");

/**
 * A corpus value with its binary, bigint, and float markers replaced by the values a binding
 * returns; the caller names the binding shape the fixture records.
 */
function hydrate<T = unknown>(value: unknown): T {
  return forged(hydrated(value));
}

function hydrated(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(hydrated);
  const record = fields(value);
  if (!value || typeof value !== "object") return value;
  if (typeof record.$bytes === "string")
    return Uint8Array.from(Buffer.from(record.$bytes, "base64"));
  if (typeof record.$bigint === "string") return BigInt(record.$bigint);
  if (typeof record.$float === "string") {
    const hex = /^[0-9a-f]{16}$/i.test(record.$float);
    const bytes = Buffer.from(record.$float, hex ? "hex" : "base64");
    return new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getFloat64(0, !hex);
  }
  return Object.fromEntries(Object.entries(record).map(([key, child]) => [key, hydrated(child)]));
}

function taggedValue(value: Column): ColValue {
  if (value.text !== undefined) return value.text;
  if (value.int !== undefined) return BigInt(value.int);
  if (value.real !== undefined) return hydrate<number>(value.real);
  if (value.bool !== undefined) return value.bool;
  if (value.undef === true) return undefined;
  return null;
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

  test("uses the production adapter for schema, commit values, and merge reads", async () => {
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
      mergeManifestRead: async () => hydrate(corpus.merge.manifest),
      mergeEffectRead: async () => hydrate(corpus.merge.effect),
      mergeEffectPageRead: async () => ({
        entries: [hydrate(corpus.merge.effect)],
        cursor: null,
        isDone: true,
      }),
      mergeMaterializeRead: async () => hydrate(corpus.merge.materialization),
    });
    await binding.setup(corpus.schema);
    expect(setupSchema).toEqual(corpus.schema);
    const write = first(corpus.commit.batch.docWrites);
    const commit = await binding.commit({
      docWrites: [
        {
          table: write.table,
          id: write.id,
          data: hydrate(JSON.parse(write.data)),
          cols: write.cols.map((column): [string, ColValue] => [column.name, taggedValue(column)]),
          creationTime: write.creationTime,
        },
      ],
      deletes: [],
      mergeOps: corpus.commit.batch.mergeOps.map((op) => {
        const { seedJson, ...operation } = fields(hydrated(op));
        return forged({ ...operation, seed: decode(text(seedJson)), update: hydrated(op.update) });
      }),
      mergeRestores: corpus.commit.batch.mergeRestores.map((restore) => hydrate(restore)),
    });
    const written = first(captured?.docWrites ?? [], "captured write");
    expect(written.cols).toMatchObject([
      { name: "rank", int: "9007199254740993" },
      { name: "negativeZero", real: -0 },
      { name: "missing", undef: true },
      { name: "null" },
    ]);
    expect(Object.is(at(written.cols, 1, "real"), -0)).toBe(true);
    expect(JSON.parse(written.data)).toMatchObject(fields(corpus.commit.encodedData));
    expect(at(captured?.mergeOps, 0)).toMatchObject({ seedJson: '"before"' });
    expect(commit).toMatchObject({ changedTables: ["documents"], commitSeq: 2, commitTs: 2n });
    expect(commit.mergeOps?.[0]).toMatchObject({
      actorId: "00000000000000000000000000000001",
      effectId: "effect:1",
      payload: "AQID",
    });

    await expect(
      binding.merge.manifest.read("documents", "documents:1", "body"),
    ).resolves.toMatchObject({
      epoch: 2,
      frontier: Uint8Array.from([1, 2]),
    });
    await expect(
      binding.merge.effect.read("documents", "documents:1", "body", "effect:1"),
    ).resolves.toMatchObject({
      effectId: "effect:1",
      createdTime: 3,
      bytes: Uint8Array.from([1, 2, 3]),
    });
    const [materialized] = await binding.merge.materialize.read("documents", "documents:1");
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
    const result = hydrate<BindingCommitResult>(corpus.commit.result);
    mutate(fields(at(result, "mergeOps", 0)));
    const binding = adapter({
      clear: async () => undefined,
      clockRead: () => 1,
      close: async () => undefined,
      setup: async () => undefined,
      commit: async () => result,
    });
    await expect(binding.commit({ deletes: [], docWrites: [] })).rejects.toThrow(
      "merge wire operation actorId must be a nonzero lowercase 32-hex string",
    );
  });

  test("preserves the native author, refusal, and change operations shared by Node and WASM", async () => {
    let authored: unknown;
    const execution = {
      groupId: hydrate<NativeFieldToken>(corpus.merge.refusal.id),
      result: null,
      update: new Uint8Array(),
    };
    const binding = adapter({
      clear: async () => undefined,
      clockRead: () => 1,
      close: async () => undefined,
      setup: async () => undefined,
      mergeManifestRead: async () => undefined,
      mergeMaterializeRead: async () => [],
      mergeMaterializedRead: async () => undefined,
      mergeFieldHasPending: async () => false,
      mergeFieldAuthorExecute: (request, plan) => {
        authored = request;
        expect(plan).toBe('{"commands":[],"result":{"type":"null"}}');
        return Promise.resolve(execution);
      },
      mergeFieldVisibilityEncode: async () => forged({}),
      mergeRefusalCount: async () => 1n,
      mergeRefusalGet: async () => hydrate(corpus.merge.refusal),
      mergeRefusalList: async () => ({
        page: [hydrate(corpus.merge.refusal)],
        isDone: true,
        continueCursor: "cursor:1",
      }),
      mergeRefusalRemove: async () => false,
      mergeChangeList: async () => corpus.merge.changePage,
    });
    const native = nativeSurface(binding);
    await expect(
      native.mergeFieldAuthorExecute(
        corpus.merge.author,
        '{"commands":[],"result":{"type":"null"}}',
      ),
    ).resolves.toBe(execution);
    expect(authored).toEqual(corpus.merge.author);
    await expect(
      native.mergeRefusalGet?.({
        table: "documents",
        rowId: "documents:1",
        field: "body",
        id: hydrate(corpus.merge.refusal.id),
      }),
    ).resolves.toMatchObject(hydrate(corpus.merge.refusal));
    await expect(
      native.mergeChangeList?.({
        table: "documents",
        rowId: "documents:1",
        field: "body",
        limit: 1,
      }),
    ).resolves.toEqual(corpus.merge.changePage);
    await expect(
      native.mergeRefusalRemove?.({
        table: "documents",
        rowId: "documents:1",
        field: "body",
        id: hydrate(corpus.merge.refusal.id),
      }),
    ).resolves.toBe(false);
  });
});
