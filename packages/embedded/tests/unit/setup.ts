import { describe, expect, test, vi } from "vitest";

import { Setup, type StoreSetupCandidate } from "../../src/storage/setup";
import type { StoreSchema } from "../../src/storage/types";
import { setupWorkspaceSchema } from "../../src/storage/workspace";
import { FakeStore, type StoreDrawn } from "../testkit/fake/store";

const source: StoreSchema = { hash: "source", tables: [] };
const target: StoreSchema = { hash: "target", setupHash: "setup", tables: [] };

const noQueue = JSON.stringify({ cursor: null, records: [] });

/** A store that answers every setup step, recording each on `events`. */
function fakeStore(
  prepared: StoreSetupCandidate,
  events: string[],
  drawn: StoreDrawn = {},
): FakeStore {
  const step = async (generation: number, name: string) => {
    events.push(`${name}:${generation}`);
    return { done: true, records: 0 };
  };
  return new FakeStore({
    migration: {
      prepare: async (schema) => {
        events.push(`prepare:${schema.hash}`);
        return prepared;
      },
      copy: (generation) => step(generation, "copy"),
      bind: async (schema, generation) => {
        events.push(`bind:${schema.hash}:${generation}`);
      },
      materialize: (generation) => step(generation, "materialize"),
      unbind: async () => {
        events.push("unbind");
      },
      complete: async (generation) => {
        events.push(`complete:${generation}`);
      },
      finalize: async (schema, generation) => {
        events.push(`finalize:${schema.hash}:${generation}`);
      },
      cutover: async (schema, generation) => {
        events.push(`cutover:${schema.hash}:${generation}`);
      },
      delete: (generation) => step(generation, "delete"),
      policy: {
        read: async (generation) => {
          events.push(`policy:${generation}`);
          return JSON.stringify({ done: true });
        },
        write: async () => true,
      },
      disposition: { write: async () => undefined },
    },
    origin: {
      page: {
        read: async (generation) => {
          events.push(`validate:${generation}`);
          return noQueue;
        },
      },
    },
    doc: {
      read: async () => undefined,
      page: { read: async () => ({ cursor: null, docs: [] }) },
    },
    setup: async (schema) => {
      events.push(`setup:${schema.hash}`);
    },
    ...drawn,
  });
}

function prepared(overrides: Partial<StoreSetupCandidate> = {}): StoreSetupCandidate {
  return {
    activeGeneration: 1,
    generation: 2,
    required: true,
    resumed: false,
    deletedGenerations: [],
    setupComplete: true,
    sourceSchema: source,
    ...overrides,
  };
}

const runner =
  (events: string[]) => async (spec: { schema: StoreSchema; mode: string; remote: boolean }) => {
    events.push(`runner:${spec.schema.hash}:${spec.mode}:${String(spec.remote)}`);
    return spec;
  };

describe("store setup", () => {
  test("publishes an automatic package upgrade without application setup", async () => {
    const events: string[] = [];
    const store = fakeStore(prepared({ deletedGenerations: [0] }), events);
    const setup = new Setup(store, { runner: runner(events), remote: true, schema: target });

    await expect(setup.open()).resolves.toMatchObject({ mode: "active" });

    expect(events).toEqual([
      "prepare:target",
      "copy:2",
      "policy:2",
      "finalize:target:2",
      "bind:target:2",
      "materialize:2",
      "validate:2",
      "unbind",
      "cutover:target:2",
      "runner:target:active:true",
      "delete:0",
      "delete:1",
    ]);
  });

  test("resumes setup in a remote-free workspace before exact-target validation", async () => {
    const events: string[] = [];
    const workspace = setupWorkspaceSchema(source, target);
    const store = fakeStore(prepared({ resumed: true, setupComplete: false }), events);

    await new Setup(store, {
      runner: runner(events),
      remote: true,
      schema: target,
      action: async (spec) => {
        events.push(`action:${spec.mode}:${String(spec.remote)}`);
      },
    }).open();

    expect(events).toEqual([
      "prepare:target",
      "copy:2",
      "policy:2",
      `bind:${workspace.hash}:2`,
      "materialize:2",
      `runner:${workspace.hash}:setup:false`,
      "action:setup:false",
      "complete:2",
      "unbind",
      "finalize:target:2",
      "bind:target:2",
      "materialize:2",
      "validate:2",
      "unbind",
      "cutover:target:2",
      "runner:target:active:true",
      "delete:1",
    ]);
  });

  test("unbinds but leaves caller-owned storage open when setup fails", async () => {
    const events: string[] = [];
    const workspace = setupWorkspaceSchema(source, target);
    const store = fakeStore(prepared({ setupComplete: false }), events);
    const setup = new Setup(store, {
      runner: runner(events),
      remote: false,
      schema: target,
      action: async () => {
        events.push("action");
        throw new Error("setup failed");
      },
    });

    await expect(setup.open()).rejects.toThrow("setup failed");

    expect(events).toEqual([
      "prepare:target",
      "copy:2",
      "policy:2",
      `bind:${workspace.hash}:2`,
      "materialize:2",
      `runner:${workspace.hash}:setup:false`,
      "action",
      "unbind",
    ]);
  });

  test("releases a candidate the store took before its bind failed", async () => {
    const events: string[] = [];
    const base = fakeStore(prepared(), events);
    const store = backend({
      ...base,
      migration: {
        ...base.migration,
        bind: async (schema, generation) => {
          events.push(`bind:${schema.hash}:${generation}`);
          throw new Error("journal write failed");
        },
      },
    });
    const setup = new Setup(store, { runner: runner(events), remote: false, schema: target });

    await expect(setup.open()).rejects.toThrow("journal write failed");

    expect(events.slice(-2)).toEqual(["bind:target:2", "unbind"]);
  });

  test("preserves the active generation when matching setup is absent", async () => {
    const events: string[] = [];
    const store = fakeStore(prepared({ setupComplete: false }), events);

    await expect(
      new Setup(store, { runner: runner(events), remote: false, schema: target }).open(),
    ).rejects.toThrow("requires its matching setup action");

    expect(events).toEqual(["prepare:target", "copy:2", "policy:2"]);
  });

  test("keeps warm open physical setup automatic", async () => {
    const events: string[] = [];
    const store = fakeStore(prepared({ required: false }), events);

    await new Setup(store, { runner: runner(events), remote: false, schema: target }).open();

    expect(events).toEqual(["prepare:target", "setup:target", "runner:target:active:false"]);
  });

  test("bounded-deletes a stale candidate before preparing the requested target", async () => {
    const events: string[] = [];
    let prepareCalls = 0;
    let deleteCalls = 0;
    const store = fakeStore(prepared(), events, {
      migration: {
        ...fakeStore(prepared(), events).migration,
        prepare: async (schema) => {
          events.push(`prepare:${schema.hash}`);
          prepareCalls += 1;
          return prepareCalls === 1
            ? prepared({ cleanupGeneration: 7, generation: 7, required: false })
            : prepared({ generation: 8 });
        },
        delete: async (generation) => {
          events.push(`delete:${generation}`);
          deleteCalls += 1;
          return { done: deleteCalls !== 1, records: deleteCalls === 1 ? 512 : 0 };
        },
      },
    });

    await new Setup(store, {
      runner: runner(events),
      progress: () => {
        events.push("progress");
      },
      remote: false,
      schema: target,
    }).open();

    expect(events.slice(0, 8)).toEqual([
      "prepare:target",
      "progress",
      "delete:7",
      "progress",
      "delete:7",
      "progress",
      "prepare:target",
      "progress",
    ]);
    expect(events.filter((event) => event.startsWith("delete:"))).toEqual([
      "delete:7",
      "delete:7",
      "delete:1",
    ]);
  });
});

/** A setup whose only store-side checks are the ones under test: the target rows and queue. */
function checked(
  schema: StoreSchema,
  drawn: StoreDrawn,
): Promise<{ schema: StoreSchema; mode: string; remote: boolean }> {
  const events: string[] = [];
  return new Setup(fakeStore(prepared(), events, drawn), {
    runner: runner(events),
    remote: false,
    schema,
  }).open();
}

function policyRecords(records: unknown[], write = vi.fn(async () => true)) {
  const events: string[] = [];
  const base = fakeStore(prepared(), events);
  return {
    write,
    store: {
      migration: {
        ...base.migration,
        policy: {
          read: async () => JSON.stringify({ cursor: null, done: false, state: "collecting" }),
          write,
        },
      },
      origin: { page: { read: async () => JSON.stringify({ cursor: null, records }) } },
    } satisfies StoreDrawn,
  };
}

describe("store setup checks", () => {
  test("rejects carried documents that the target validator does not accept", async () => {
    const schema: StoreSchema = {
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

    await expect(
      checked(schema, {
        doc: {
          read: async () => undefined,
          page: {
            read: async () => ({
              cursor: null,
              docs: [{ _creationTime: 1, _id: "docs:1", status: 7 }],
            }),
          },
        },
      }),
    ).rejects.toThrow(
      'Candidate migration generation 2 rejected docs row "docs:1": docs.status must be a string; received a number',
    );
  });

  test("names the candidate generation and the row when a hydrated field is absent", async () => {
    const schema: StoreSchema = {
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

    await expect(
      checked(schema, {
        doc: {
          read: async () => undefined,
          page: {
            read: async () => ({
              cursor: null,
              docs: [{ _creationTime: 1, _id: "documents:abc" }],
            }),
          },
        },
      }),
    ).rejects.toThrow(
      'Candidate migration generation 2 rejected documents row "documents:abc": documents.body is required but absent',
    );
  });

  test("retains an invalid orphan local-field origin without publishing it", async () => {
    const schema: StoreSchema = {
      hash: "target-local-field",
      tables: [
        {
          name: "docs",
          placement: "replicated",
          columns: [],
          indexes: [],
          localFields: [{ field: "draft", validator: { type: "string" } }],
        },
      ],
    };
    const disposition = vi.fn(async () => undefined);
    const base = fakeStore(prepared(), []);

    await expect(
      checked(schema, {
        migration: { ...base.migration, disposition: { write: disposition } },
        origin: {
          page: {
            read: async () =>
              JSON.stringify({
                cursor: null,
                records: [
                  {
                    identityKey: "anonymous",
                    kind: 3,
                    recordKey: btoa("docs\0docs:missing\0draft"),
                    flags: 0,
                    payload: btoa(
                      JSON.stringify({
                        table: "docs",
                        id: "docs:missing",
                        field: "draft",
                        value: 7,
                      }),
                    ),
                  },
                ],
              }),
          },
        },
      }),
    ).resolves.toMatchObject({ mode: "active" });
    expect(disposition).toHaveBeenCalledWith({
      generation: 2,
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
    const schema: StoreSchema = {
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
    const envelope = (commitSeq: number, status: unknown) => ({
      flags: 0,
      identityKey: "alice",
      kind: 5,
      payload: btoa(
        JSON.stringify({
          afterImages: [
            { content: "value", rowId: `docs:${commitSeq}`, table: "docs", value: { status } },
          ],
          commitSeq,
          mutationId: `mutation:${commitSeq}`,
        }),
      ),
      recordKey: btoa(`mutation:${commitSeq}`),
    });
    const { store, write } = policyRecords([envelope(3, "valid"), envelope(4, 7), envelope(5, 8)]);

    await checked(schema, store);

    expect(write).toHaveBeenNthCalledWith(
      1,
      2,
      JSON.stringify({
        collectComplete: true,
        cursor: null,
        thresholds: [{ commitSeq: 4, identityKey: "alice" }],
      }),
    );
  });

  test("admits a persisted structural document envelope when the target field matches", async () => {
    const schema: StoreSchema = {
      hash: "target-doc-queue",
      tables: [
        {
          name: "docs",
          placement: "replicated",
          columns: [],
          mergeFields: [{ field: "body", kind: "doc", projection: { type: "object", value: {} } }],
          indexes: [],
        },
      ],
    };
    const { store, write } = policyRecords([
      {
        flags: 0,
        identityKey: "alice",
        kind: 5,
        payload: btoa(
          JSON.stringify({
            commitSeq: 3,
            merge: [{ field: "body", kind: "doc", rowId: "docs:1", table: "docs", update: "AQID" }],
            mutationId: "mutation:3",
          }),
        ),
        recordKey: btoa("mutation:3"),
      },
    ]);

    await checked(schema, store);

    expect(write).toHaveBeenCalledWith(
      2,
      JSON.stringify({ collectComplete: true, cursor: null, thresholds: [] }),
    );
  });
});
