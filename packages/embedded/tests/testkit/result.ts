import { convexToJson, type Value } from "convex/values";

import { Folded, type HeldScope } from "./scope";
import { FakeRemote } from "./fake/remote";
import { emptyMergeStorage, hostedMapping, orderedRows } from "./storage";
import type {
  CountSpec,
  DocAnswer,
  DocPage,
  DocRead,
  IdMapping,
  ReadSpec,
  RemoteScope,
  RemoteSurface,
  ResultEntry,
  RuntimeStorage,
  RuntimeStorageReader,
  StoredDoc,
  StoreSchema,
  WriteBatch,
} from "../../src/storage/types";

export type Member = { table: string; rowId: string };

export type Row = { path: string; table: string; rowId: string };

/** One row of the page membership a pull ships: the deployment owed this replica a twin for it. */
export const member = (rowId: string, table = "messages"): Member => ({ table, rowId });

export const skeletonBytes = (value: Value): Uint8Array =>
  new TextEncoder().encode(JSON.stringify(convexToJson(value)));

export const pathBytes = (rows: readonly Row[], members: readonly Member[] = []): Uint8Array =>
  new TextEncoder().encode(JSON.stringify({ rows, members }));

/** A retained result entry of `fn` under `key`, carrying `skeleton` and the rows it splices. */
export function entry(
  key: string,
  fn: string,
  skeleton: Value,
  rows: readonly Row[] = [],
  members: readonly Member[] = [],
): ResultEntry {
  return {
    key,
    function: fn,
    args: "{}",
    schemaHash: "local",
    moduleHash: "local",
    skeleton: skeletonBytes(skeleton),
    paths: pathBytes(rows, members),
    skeletonHash: "test",
    clock: 1,
  };
}

export class RetainedResultStore implements RuntimeStorage {
  private time = 1;
  readonly docs = new Map<string, StoredDoc>();
  readonly bases = new Map<string, StoredDoc>();
  readonly ids = new Map<string, IdMapping>();
  readonly results = new Map<string, ResultEntry>();
  scope: HeldScope | undefined;
  private readonly folded = new Folded();
  resultReads = 0;

  /** The first subscription of the published scope; an unpublished scope fails the test here. */
  get subscription(): HeldScope["subscriptions"][number] {
    const subscription = this.scope?.subscriptions[0];
    if (!subscription) throw new Error("scope not published");
    return subscription;
  }

  constructor(
    private readonly schema: StoreSchema,
    private readonly withRemote = true,
  ) {}

  readonly capabilities = { hasExactBounds: false };

  readonly doc = {
    read: (_table: string, id: string): Promise<StoredDoc | undefined> =>
      Promise.resolve(this.docs.get(id)),
    batch: {
      read: (requests: readonly DocRead[]): Promise<DocAnswer[]> =>
        Promise.resolve(
          requests.map((request): DocAnswer =>
            request.kind === "doc"
              ? { kind: "doc", doc: this.docs.get(request.id) }
              : { kind: "error", error: new Error(`the fake reads no ${request.kind} in a batch`) },
          ),
        ),
    },
    version: {
      read: (_table: string, _id: string): Promise<number | undefined> => Promise.resolve(1),
    },
    page: {
      read: (spec: ReadSpec): Promise<DocPage> =>
        Promise.resolve({ cursor: null, docs: this.rows(spec) }),
    },
    count: {
      read: (_spec: CountSpec): Promise<number | null> => Promise.resolve(null),
    },
    base: {
      read: (_table: string, id: string): Promise<StoredDoc | undefined> =>
        Promise.resolve(this.bases.get(id)),
    },
  };

  readonly merge = emptyMergeStorage();

  readonly clock = { read: (): number => this.time++ };

  readonly id = {
    write: (mapping: IdMapping): Promise<void> => {
      this.ids.set(`${mapping.table}\0${mapping.localId}`, { ...mapping });
      return Promise.resolve();
    },
    read: (table: string, localId: string): Promise<IdMapping | undefined> =>
      Promise.resolve(this.ids.get(`${table}\0${localId}`)),
    hosted: {
      read: (table: string, convexId: string): Promise<IdMapping | undefined> =>
        Promise.resolve(hostedMapping(this.ids.values(), table, convexId)),
    },
    page: {
      read: (table: string): Promise<IdMapping[]> =>
        Promise.resolve([...this.ids.values()].filter((mapping) => mapping.table === table)),
    },
    delete: (table: string, localId: string): Promise<void> => {
      this.ids.delete(`${table}\0${localId}`);
      return Promise.resolve();
    },
  };

  readonly result = {
    read: (key: string): Promise<ResultEntry | undefined> => {
      this.resultReads += 1;
      return Promise.resolve(this.results.get(key));
    },
    write: (entry: ResultEntry): Promise<boolean> => {
      this.results.set(entry.key, entry);
      return Promise.resolve(true);
    },
    delete: (key: string): Promise<void> => {
      this.results.delete(key);
      return Promise.resolve();
    },
  };

  get remote(): RemoteSurface | undefined {
    if (!this.withRemote) return undefined;
    return new FakeRemote({
      scope: {
        write: (scope: RemoteScope): Promise<void> => {
          this.scope = this.folded.take(scope);
          return Promise.resolve();
        },
      },
    });
  }

  commit(_batch: WriteBatch): Promise<never> {
    return Promise.reject(new Error("RetainedResultStore does not commit; seed directly"));
  }

  private rows(spec: ReadSpec): StoredDoc[] {
    return orderedRows(this.schema, this.docs.values(), spec);
  }
}

export function resultReader(
  present: Map<string, StoredDoc>,
  bases: Map<string, StoredDoc>,
  mappings: ReadonlyArray<{ localId: string; convexId: string }>,
): RuntimeStorageReader {
  const stored = mappings.map((mapping) => ({
    table: "messages",
    localId: mapping.localId,
    mapping: "mapped" as const,
    convexId: mapping.convexId,
    createdTime: 1,
    updatedTime: 1,
  }));
  return {
    doc: {
      read: (_table: string, id: string) => Promise.resolve(present.get(id)),
      version: { read: () => Promise.resolve(1) },
      page: { read: () => Promise.resolve({ cursor: null, docs: [] }) },
      count: { read: () => Promise.resolve(null) },
      base: { read: (_table: string, id: string) => Promise.resolve(bases.get(id)) },
    },
    merge: emptyMergeStorage(),
    id: {
      write: () => Promise.resolve(),
      read: () => Promise.resolve(undefined),
      hosted: {
        read: (table: string, convexId: string) =>
          Promise.resolve(hostedMapping(stored, "messages", convexId)),
      },
      page: { read: () => Promise.resolve(stored) },
    },
  };
}
