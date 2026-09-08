import { describe, expect, test, vi } from "vitest";

import { applyQueuedMutationPolicy, validateStoreSetup } from "../../src/storage/migrations";
import { setupWorkspaceSchema } from "../../src/storage/workspace";
import type { RuntimeStorage, StoreSchema } from "../../src/storage/types";

const source: StoreSchema = {
  hash: "source",
  tables: [
    {
      name: "docs",
      placement: "device",
      columns: [{ name: "status", field: "state" }],
      crdtFields: [{ field: "body", kind: "text" }],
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
      crdtFields: [{ field: "body", kind: "count" }],
      document: { type: "number" } as never,
      indexes: [{ name: "by_status", fields: ["phase"], columns: ["status"] }],
    },
  ],
};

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
    expect(table.crdtFields).toEqual([{ field: "body", kind: "count" }]);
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
      doc: {
        page: {
          read: async () => ({
            cursor: null,
            docs: [{ _creationTime: 1, _id: "docs:1", status: 7 }],
          }),
        },
      },
    } as unknown as RuntimeStorage;

    await expect(validateStoreSetup(store, targetSchema)).rejects.toThrow(
      'The target schema rejected docs row "docs:1": docs.status must be a string; received a number',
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
      doc: {
        page: {
          read: async () => ({
            cursor: null,
            docs: [{ _creationTime: 1, _id: "documents:abc" }],
          }),
        },
      },
    } as unknown as RuntimeStorage;
    const binding = {
      migrationBegin: async () => "{}",
      migrationCommit: async () => undefined,
      migrationRecordDispositionWrite: async () => undefined,
      originPageRead: async () => JSON.stringify({ cursor: null, records: [] }),
    };

    await expect(validateStoreSetup(store, targetSchema, binding, 7)).rejects.toThrow(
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
    const store = {
      doc: {
        read: async () => undefined,
        page: { read: async () => ({ cursor: null, docs: [] }) },
      },
    } as unknown as RuntimeStorage;
    const disposition = vi.fn(async () => undefined);
    const binding = {
      migrationBegin: async () => "{}",
      migrationCommit: async () => undefined,
      migrationRecordDispositionWrite: disposition,
      originPageRead: async () =>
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
    };

    await expect(validateStoreSetup(store, targetSchema, binding, 1)).resolves.toBeUndefined();
    expect(disposition).toHaveBeenCalledWith(
      1,
      "anonymous",
      3,
      expect.any(Uint8Array),
      "__embedded_target_contract__",
      "target contract does not accept docs.draft without a base document: docs.draft must be a string; received a number",
      false,
    );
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
    const policy = vi.fn(async (_generation: number, request: string) => {
      return (JSON.parse(request) as { collectComplete: boolean }).collectComplete;
    });
    const envelope = (commitSeq: number, status: unknown) => ({
      afterImages: [
        { content: "value", rowId: `docs:${commitSeq}`, table: "docs", value: { status } },
      ],
      commitSeq,
      mutationId: `mutation:${commitSeq}`,
    });
    const binding = {
      migrationBegin: async () => "{}",
      migrationCommit: async () => undefined,
      migrationQueuePolicyStateRead: async () =>
        JSON.stringify({ cursor: null, done: false, state: "collecting" }),
      migrationQueuePolicyWrite: policy,
      migrationRecordDispositionWrite: async () => undefined,
      originPageRead: async () =>
        JSON.stringify({
          cursor: null,
          records: [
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
          ],
        }),
    };

    await applyQueuedMutationPolicy(binding, targetSchema, 9);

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
          crdtFields: [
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
    const policy = vi.fn(async (_generation: number, request: string) => {
      return (JSON.parse(request) as { collectComplete: boolean }).collectComplete;
    });
    const binding = {
      migrationBegin: async () => "{}",
      migrationCommit: async () => undefined,
      migrationQueuePolicyStateRead: async () =>
        JSON.stringify({ cursor: null, done: false, state: "collecting" }),
      migrationQueuePolicyWrite: policy,
      migrationRecordDispositionWrite: async () => undefined,
      originPageRead: async () =>
        JSON.stringify({
          cursor: null,
          records: [
            {
              flags: 0,
              identityKey: "alice",
              kind: 5,
              payload: btoa(
                JSON.stringify({
                  commitSeq: 3,
                  crdt: [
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
          ],
        }),
    };

    await applyQueuedMutationPolicy(binding, targetSchema, 10);

    expect(policy).toHaveBeenCalledWith(
      10,
      JSON.stringify({ collectComplete: true, cursor: null, thresholds: [] }),
    );
  });
});
