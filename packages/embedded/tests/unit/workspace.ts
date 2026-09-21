import { describe, expect, test, vi } from "vitest";

import { Migration, type MigrationStore } from "../../src/storage/migrations";
import { setupWorkspaceSchema } from "../../src/storage/workspace";
import { NativeStore } from "../../src/storage/native";
import { sketch, type NativeSketch } from "../testkit/native";
import type { StoreSchema } from "../../src/storage/types";

/** The migration port over a piecemeal native fake. */
const port = (fake: NativeSketch): NativeStore => new NativeStore(sketch(fake));

const source: StoreSchema = {
  hash: "source",
  tables: [
    {
      name: "docs",
      placement: "device",
      columns: [{ name: "status", field: "state" }],
      mergeFields: [{ field: "body", kind: "text" }],
      document: { type: "string" } as never,
      indexes: [{ name: "by_status", fields: ["state"], columns: ["status"] }],
    },
  ],
};

const target: StoreSchema = {
  hash: "target",
  tables: [
    {
      name: "docs",
      placement: "device",
      columns: [{ name: "status", field: "phase" }],
      mergeFields: [{ field: "body", kind: "count" }],
      document: { type: "number" } as never,
      indexes: [{ name: "by_status", fields: ["phase"], columns: ["status"] }],
    },
  ],
};

function collectingQueuePolicy() {
  return vi.fn(async (_generation: number, request: string) => {
    return (JSON.parse(request) as { collectComplete: boolean }).collectComplete;
  });
}

/** A policy step reads no documents; the store is its binding alone. */
function policyStore(binding: NativeStore): MigrationStore {
  return {
    binding,
    doc: {
      read: () => Promise.reject(new Error("policy reads no document")),
      page: { read: () => Promise.reject(new Error("policy reads no page")) },
    },
  };
}

function queuedMutationBinding(
  policy: (generation: number, request: string) => Promise<boolean>,
  records: unknown[],
): NativeStore {
  return port({
    migration: () => ({
      prepare: async () => "{}",
      cutover: async () => undefined,
      policyRead: async () => JSON.stringify({ cursor: null, done: false, state: "collecting" }),
      policyWrite: policy,
      dispositionWrite: async () => undefined,
    }),
    origin: () => ({ pageRead: async () => JSON.stringify({ cursor: null, records }) }),
  });
}

describe("candidate setup workspace", () => {
  test("keeps source projections privately while target semantics own public names", () => {
    const workspace = setupWorkspaceSchema(source, target);
    const table = workspace.tables[0]!;
    const sourceColumn = table.columns.find((column) => column.field === "state")!;
    const sourceIndex = table.indexes.find((index) => index.fields[0] === "state")!;

    expect(table.document).toEqual(target.tables[0]!.document);
    expect(sourceColumn.name).toMatch(/^setup_c_[0-9a-f]{40}$/);
    expect(table.columns).toContainEqual({ name: "status", field: "phase" });
    expect(sourceIndex.name).toMatch(/^setup_i_[0-9a-f]{40}$/);
    expect(sourceIndex.columns).toEqual([sourceColumn.name]);
    expect(table.indexes).toContainEqual({
      name: "by_status",
      fields: ["phase"],
      columns: ["status"],
    });
    expect(table.mergeFields).toEqual([{ field: "body", kind: "count" }]);
  });

  test("allocates collision-safe bounded aliases across three skipped shapes", () => {
    const compatibility: StoreSchema = {
      ...target,
      hash: "compatibility",
      tables: [
        {
          ...target.tables[0]!,
          columns: [{ name: "status", field: "stage" }],
          indexes: [{ name: "by_status", fields: ["stage"], columns: ["status"] }],
        },
      ],
    };
    const sourceToCompatibility = setupWorkspaceSchema(source, compatibility);
    const workspace = setupWorkspaceSchema(sourceToCompatibility, target);
    const table = workspace.tables[0]!;
    const columnNames = table.columns.map((column) => column.name);
    const indexNames = table.indexes.map((index) => index.name);

    expect(new Set(columnNames).size).toBe(columnNames.length);
    expect(new Set(indexNames).size).toBe(indexNames.length);
    expect(columnNames.every((name) => new TextEncoder().encode(name).length <= 64)).toBe(true);
    expect(indexNames.every((name) => new TextEncoder().encode(name).length <= 64)).toBe(true);
    expect(
      table.columns.map((column) => column.field).sort((a, b) => a!.localeCompare(b!)),
    ).toEqual(["phase", "stage", "state"]);
  });

  test("rejects carried documents that the target validator does not accept", async () => {
    const targetSchema: StoreSchema = {
      hash: "target-validator",
      tables: [
        {
          name: "docs",
          placement: "device",
          columns: [],
          document: {
            type: "object",
            value: { status: { fieldType: { type: "string" }, optional: false } },
          },
          indexes: [],
        },
      ],
    };
    const store = {
      binding: port({}),
      doc: {
        read: async () => undefined,
        page: {
          read: async () => ({
            cursor: null,
            docs: [{ _creationTime: 1, _id: "docs:1", status: 7 }],
          }),
        },
      },
    };

    await expect(new Migration(store, targetSchema, 3).validate()).rejects.toThrow(
      'Candidate migration generation 3 rejected docs row "docs:1": docs.status must be a string; received a number',
    );
  });

  test("names the candidate generation and the row when a hydrated field is absent", async () => {
    const targetSchema: StoreSchema = {
      hash: "target-absent-field",
      tables: [
        {
          name: "documents",
          placement: "replicated",
          columns: [],
          document: {
            type: "object",
            value: { body: { fieldType: { type: "string" }, optional: false } },
          },
          indexes: [],
        },
      ],
    };
    const store = {
      binding: port({
        migration: () => ({
          prepare: async () => "{}",
          cutover: async () => undefined,
          dispositionWrite: async () => undefined,
        }),
        origin: () => ({ pageRead: async () => JSON.stringify({ cursor: null, records: [] }) }),
      }),
      doc: {
        read: async () => undefined,
        page: {
          read: async () => ({
            cursor: null,
            docs: [{ _creationTime: 1, _id: "documents:abc" }],
          }),
        },
      },
    };

    await expect(new Migration(store, targetSchema, 7).validate()).rejects.toThrow(
      'Candidate migration generation 7 rejected documents row "documents:abc": documents.body is required but absent',
    );
  });

  test("retains an invalid orphan local-field origin without publishing it", async () => {
    const targetSchema: StoreSchema = {
      hash: "target-local-field",
      tables: [
        {
          name: "docs",
          placement: "replicated",
          columns: [],
          indexes: [],
          localFields: [{ field: "draft", validator: { type: "string" } as never }],
        },
      ],
    };
    const disposition = vi.fn(async () => undefined);
    const binding = port({
      migration: () => ({
        prepare: async () => "{}",
        cutover: async () => undefined,
        dispositionWrite: disposition,
      }),
      origin: () => ({
        pageRead: async () =>
          JSON.stringify({
            cursor: null,
            records: [
              {
                identityKey: "anonymous",
                kind: 3,
                recordKey: btoa("docs\0docs:missing\0draft"),
                flags: 0,
                payload: btoa(
                  JSON.stringify({ table: "docs", id: "docs:missing", field: "draft", value: 7 }),
                ),
              },
            ],
          }),
      }),
    });

    const store = {
      binding,
      doc: {
        read: async () => undefined,
        page: { read: async () => ({ cursor: null, docs: [] }) },
      },
    };

    await expect(new Migration(store, targetSchema, 1).validate()).resolves.toBeUndefined();
    expect(disposition).toHaveBeenCalledWith({
      generation: 1,
      identityKey: "anonymous",
      kind: 3,
      recordKey: expect.any(Uint8Array),
      migrationId: "__embedded_target_contract__",
      reason:
        "target contract does not accept docs.draft without a base document: docs.draft must be a string; received a number",
      discard: false,
    });
  });

  test("marks the first validator-incompatible queued mutation per identity", async () => {
    const targetSchema: StoreSchema = {
      hash: "target-queue",
      tables: [
        {
          name: "docs",
          placement: "replicated",
          columns: [],
          document: {
            type: "object",
            value: { status: { fieldType: { type: "string" }, optional: false } },
          },
          indexes: [],
        },
      ],
    };
    const policy = collectingQueuePolicy();
    const envelope = (commitSeq: number, status: unknown) => ({
      afterImages: [
        { content: "value", rowId: `docs:${commitSeq}`, table: "docs", value: { status } },
      ],
      commitSeq,
      mutationId: `mutation:${commitSeq}`,
    });
    const binding = queuedMutationBinding(policy, [
      {
        flags: 0,
        identityKey: "alice",
        kind: 5,
        payload: btoa(JSON.stringify(envelope(3, "valid"))),
        recordKey: btoa("mutation:3"),
      },
      {
        flags: 0,
        identityKey: "alice",
        kind: 5,
        payload: btoa(JSON.stringify(envelope(4, 7))),
        recordKey: btoa("mutation:4"),
      },
      {
        flags: 0,
        identityKey: "alice",
        kind: 5,
        payload: btoa(JSON.stringify(envelope(5, 8))),
        recordKey: btoa("mutation:5"),
      },
    ]);

    await expect(new Migration(policyStore(binding), targetSchema, 9).policy()).resolves.toEqual({
      done: true,
      records: 3,
    });

    expect(policy).toHaveBeenNthCalledWith(
      1,
      9,
      JSON.stringify({
        collectComplete: true,
        cursor: null,
        thresholds: [{ commitSeq: 4, identityKey: "alice" }],
      }),
    );
  });

  test("admits a persisted structural document envelope when the target field matches", async () => {
    const targetSchema: StoreSchema = {
      hash: "target-doc-queue",
      tables: [
        {
          name: "docs",
          placement: "replicated",
          columns: [],
          mergeFields: [
            {
              field: "body",
              kind: "doc",
              projection: { type: "object", value: {} },
            },
          ],
          indexes: [],
        },
      ],
    };
    const policy = collectingQueuePolicy();
    const binding = queuedMutationBinding(policy, [
      {
        flags: 0,
        identityKey: "alice",
        kind: 5,
        payload: btoa(
          JSON.stringify({
            commitSeq: 3,
            merge: [
              {
                field: "body",
                kind: "doc",
                rowId: "docs:1",
                table: "docs",
                update: "AQID",
              },
            ],
            mutationId: "mutation:3",
          }),
        ),
        recordKey: btoa("mutation:3"),
      },
    ]);

    await expect(new Migration(policyStore(binding), targetSchema, 10).policy()).resolves.toEqual({
      done: true,
      records: 1,
    });

    expect(policy).toHaveBeenCalledWith(
      10,
      JSON.stringify({ collectComplete: true, cursor: null, thresholds: [] }),
    );
  });
});
