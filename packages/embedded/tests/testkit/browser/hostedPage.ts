import { getTimerTime } from "../../../src/lib/time.js";
import { devtoolsDistPath, devtoolsTestingDistPath } from "../../config/paths.js";

type HostedBodyContainer = { id: unknown; kind: "text" };

type HostedBodyScalar = { operationId: unknown; scalarOffset: number };

type HostedBodyText = {
  list(args: { paginationOpts: { cursor: string | null; numItems: number } }): Promise<{
    continueCursor: string;
    isDone: boolean;
    page: Array<{ scalarIds: HostedBodyScalar[]; text: string }>;
  }>;
};

type HostedBodyField = {
  close(): Promise<void>;
  container: {
    get(args: {
      ref: HostedBodyContainer;
    }): Promise<{ handle: HostedBodyText; state: "active" } | { state: "dormant" } | null>;
  };
  group: {
    create<Result>(
      operations: (group: {
        container: { create(kind: "text"): unknown };
        map: { assign(args: { key: string; target: unknown; value: unknown }): unknown };
        root: unknown;
        text: {
          insert(args: { at: unknown; target: unknown; text: string }): unknown;
          retract(args: { scalarIds: HostedBodyScalar[]; target: unknown }): unknown;
        };
      }) => Result,
    ): Promise<{ result: Result }>;
  };
  root: { get(args: { key: string }): Promise<{ value: unknown } | null> };
};

export interface HostedDocument {
  _creationTime: number;
  _id: string;
  slug: string;
  title: string;
  updatedAt: number;
}

export interface HostedRevEntry {
  doc: HostedDocument | null;
  rev: {
    crdt: Array<{ field: string; hash: string; kind: string }>;
    deleted: boolean;
    groupId: string;
    origin: string;
    parentRevId?: string;
    rowId: string;
    revId: string;
    status: string;
    table: string;
    updatedTime: number;
  };
}

export interface HostedEventSummary {
  conflicts?: unknown[];
  degradation?: string;
  detail?: unknown;
  durationMs?: number;
  error?: string;
  name?: string;
  phase?: string;
  status?: string;
  tick?: {
    changedTables?: string[];
    pullAttempted?: number;
    pushAccepted?: number;
    pushAttempted?: number;
    pushConflicts?: number;
    pushRebases?: number;
    pushFailed?: number;
    pushed?: number;
    received?: number;
    reconnected?: boolean;
    retainedRevisions?: number;
    rowsApplied?: number;
    sent?: number;
    storeJobs?: number;
    pending?: {
      inflight: number;
      mutations: number;
      scope: number;
      settlements: number;
      uploads: number;
    };
  };
  type?: string;
}

export interface HostedRemoteTickTotals {
  pullAttempted: number;
  pushAccepted: number;
  pushAttempted: number;
  pushConflicts: number;
  pushRebases: number;
  pushFailed: number;
  received: number;
  retainedRevisions: number;
  rowsApplied: number;
  sent: number;
  storeJobs: number;
}

export interface HostedOpenTiming {
  firstLocalQueryMs: number;
  localRowCount: number;
  localTitle: string | null;
}

export interface HostedDeviceState {
  close(): Promise<void>;
  create(title: string): Promise<string>;
  allDevtoolsRows(): Promise<HostedDocument[]>;
  crdtFields(): Promise<Array<Record<string, unknown>>>;
  devtoolsRows(): Promise<HostedDocument[]>;
  dirtyHeads(): Promise<Array<Record<string, unknown>>>;
  idMappings(): Promise<Array<Record<string, unknown>>>;
  projections(): Promise<Array<Record<string, unknown>>>;
  readBody(id: string): Promise<string>;
  reopenBody(id: string): Promise<void>;
  errors: string[];
  events: HostedEventSummary[];
  getSnapshot(id: string, revId: string): Promise<HostedRevEntry | null>;
  one(): Promise<HostedDocument>;
  open(remoteEnabled: boolean): Promise<void>;
  openTimed(remoteEnabled: boolean): Promise<HostedOpenTiming>;
  remoteTickTotals: HostedRemoteTickTotals;
  restoreSnapshot(id: string, revId: string): Promise<HostedRevEntry | null>;
  revs(id: string): Promise<HostedRevEntry["rev"][]>;
  rows(): Promise<HostedDocument[]>;
  snapshot(id: string): Promise<HostedRevEntry | null>;
  firstRemoteEventAfterLastOpenMs(): number | null;
  setWatchDocument(id: string | null): Promise<void>;
  storageId: string;
  writeBody(id: string, body: { delete: number; index: number; insert: string }): Promise<void>;
  writeDraft(id: string, title: string): Promise<void>;
}

export interface HostedDeviceStatus {
  allDevtoolsRows: HostedDocument[];
  crdtFields: Array<Record<string, unknown>>;
  devtoolsRows: HostedDocument[];
  dirtyHeads: Array<Record<string, unknown>>;
  errors: string[];
  events: HostedEventSummary[];
  idMappings: Array<Record<string, unknown>>;
  projections: Array<Record<string, unknown>>;
  remoteTickTotals: HostedRemoteTickTotals;
  revs: Record<string, HostedRevEntry["rev"][] | { error: string }>;
  rows: HostedDocument[];
  firstRemoteEventAfterLastOpenMs: number | null;
  storageId: string;
}

export type HostedWatchTarget =
  | { kind: "document"; id: string }
  | { kind: "list" }
  | { kind: "none" };

export async function installHostedDevicePage(
  page: import("playwright").Page,
  url: string,
  browserUrl: string,
  options: {
    device: string;
    initialWatch?: "list" | "none";
    queryLimit: number;
    remoteUrl: string;
    runId: string;
    storageId: string;
  },
): Promise<void> {
  await page.goto(`${url}?hosted=${encodeURIComponent(`${options.device}-${getTimerTime()}`)}`);
  await page.evaluate(
    async ({
      browserUrl,
      devtoolsUrl,
      devtoolsTestUrl,
      device,
      initialWatch,
      queryLimit,
      remoteUrl,
      runId,
      storageId,
    }) => {
      localStorage.setItem("convex-embedded.storageId", storageId);
      const [{ ConvexEmbeddedClient }, devtoolsModule, devtoolsTestModule] = await Promise.all([
        import(browserUrl),
        import(devtoolsUrl),
        import(devtoolsTestUrl),
      ]);
      type BrowserClient = {
        close(): Promise<void>;
        connectionState(): {
          local: { error?: { message: string }; status: string };
          replication: { error?: { message: string }; status: string; sync?: string };
        };
        open(): Promise<void>;
        mutation(name: string, args: Record<string, unknown>): Promise<unknown>;
        doc(options: {
          apply: string;
          args: { id: string };
          capability: string;
        }): Promise<HostedBodyField>;
        query(name: string, args: Record<string, unknown>): Promise<unknown>;
        watchQuery(
          name: string,
          args: Record<string, unknown>,
        ): {
          localQueryResult(): unknown;
          onUpdate(callback: () => void, onError?: (error: unknown) => void): () => void;
        };
      };
      type TestDevtoolsSource = {
        dispose(): void;
        refresh(): Promise<void>;
        getSnapshot(view: "crdt"): {
          crdt: {
            fields: Array<Record<string, unknown>>;
          };
        };
        getSnapshot(view: "storage"): {
          storage: {
            dirtyHeads?: Array<Record<string, unknown>>;
            idMappings: Array<Record<string, unknown>>;
            projections: Array<Record<string, unknown>>;
          };
        };
        listTableRows(
          table: string,
          options?: { cursor?: string | null; limit?: number },
        ): Promise<{
          cursor?: string | null;
          isDone?: boolean;
          rows?: HostedDocument[];
        }>;
      };
      const createDevtoolsSource = (
        devtoolsModule as {
          createEmbeddedDevtoolsSource(this: void, client: BrowserClient): TestDevtoolsSource;
        }
      ).createEmbeddedDevtoolsSource;
      const subscribeToDevtoolsDiagnostics = (
        devtoolsTestModule as {
          subscribeToDevtoolsDiagnostics(
            this: void,
            client: BrowserClient,
            listener: (event: unknown) => void,
          ): () => void;
        }
      ).subscribeToDevtoolsDiagnostics;
      let client: BrowserClient | undefined;
      let devtools: TestDevtoolsSource | undefined;
      const bodyFields = new Map<string, HostedBodyField>();
      let stopEvents: (() => void) | undefined;
      let stopWatch: (() => void) | undefined;
      let watchTarget: HostedWatchTarget =
        initialWatch === "none" ? { kind: "none" } : { kind: "list" };
      const errors: string[] = [];
      const events: HostedEventSummary[] = [];
      let lastOpenStartedAt: number | null = null;
      let firstRemoteEventAfterLastOpenMs: number | null = null;
      const remoteTickTotals: HostedRemoteTickTotals = {
        pullAttempted: 0,
        pushAccepted: 0,
        pushAttempted: 0,
        pushConflicts: 0,
        pushRebases: 0,
        pushFailed: 0,
        received: 0,
        retainedRevisions: 0,
        rowsApplied: 0,
        sent: 0,
        storeJobs: 0,
      };
      const pushEvent = (event: HostedEventSummary) => {
        if (
          event.type === "remote" &&
          lastOpenStartedAt !== null &&
          firstRemoteEventAfterLastOpenMs === null
        ) {
          firstRemoteEventAfterLastOpenMs = performance.now() - lastOpenStartedAt;
        }
        if (event.type === "remote" && event.tick !== undefined) {
          remoteTickTotals.pullAttempted += event.tick.pullAttempted ?? 0;
          remoteTickTotals.pushAccepted += event.tick.pushAccepted ?? 0;
          remoteTickTotals.pushAttempted += event.tick.pushAttempted ?? 0;
          remoteTickTotals.pushConflicts += event.tick.pushConflicts ?? 0;
          remoteTickTotals.pushRebases += event.tick.pushRebases ?? 0;
          remoteTickTotals.pushFailed += event.tick.pushFailed ?? 0;
          remoteTickTotals.received += event.tick.received ?? 0;
          remoteTickTotals.retainedRevisions += event.tick.retainedRevisions ?? 0;
          remoteTickTotals.rowsApplied += event.tick.rowsApplied ?? 0;
          remoteTickTotals.sent += event.tick.sent ?? 0;
          remoteTickTotals.storeJobs += event.tick.storeJobs ?? 0;
        }
        events.push(event);
        if (events.length > 2_000) events.splice(0, events.length - 2_000);
      };
      (
        globalThis as typeof globalThis & {
          __CONVEX_EMBEDDED_DEBUG_LOG__?: (event: {
            detail?: unknown;
            phase: string;
            source: "worker";
          }) => void;
        }
      ).__CONVEX_EMBEDDED_DEBUG_LOG__ = (event) => {
        if (
          !event.phase.startsWith("worker:remote") &&
          !event.phase.startsWith("worker:coordination")
        ) {
          return;
        }
        pushEvent({ detail: event.detail, phase: event.phase, type: "debug" });
      };
      const delay = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
      const formatError = (error: unknown) =>
        error instanceof Error ? `${error.name}: ${error.message}` : String(error);
      const startWatch = () => {
        stopWatch?.();
        stopWatch = undefined;
        if (!client || watchTarget.kind === "none") return;
        // A watch's args are the pull scope the deployment re-runs, and `documents` declares two
        // CRDT fields, so an unscoped window over a shared deployment crosses the component's
        // 128-field materialization bound at 65 rows. `prefix` holds the scope inside the run.
        const watch =
          watchTarget.kind === "document"
            ? client.watchQuery("documents:read", { id: watchTarget.id })
            : client.watchQuery("documents:read", { limit: queryLimit, prefix: runId });
        stopWatch = watch.onUpdate(
          () => {
            try {
              const result = watch.localQueryResult();
              if (watchTarget.kind === "document") {
                const row = result as HostedDocument | null;
                if (row && !row.title.startsWith(`${runId}:`)) {
                  errors.push(`target document escaped run scope: ${row.title}`);
                }
              } else {
                ((result ?? []) as HostedDocument[]).filter((row) =>
                  row.title.startsWith(`${runId}:`),
                );
              }
            } catch (error) {
              errors.push(formatError(error));
            }
          },
          (error) => errors.push(formatError(error)),
        );
      };
      const summarizeEvent = (event: unknown): HostedEventSummary => {
        if (!event || typeof event !== "object") return {};
        const item = event as HostedEventSummary & {
          incarnation?: string;
          generation?: number;
          sequence?: number;
        };
        return {
          ...(item.type === undefined ? {} : { type: item.type }),
          ...(item.name === undefined ? {} : { name: item.name }),
          ...(item.phase === undefined ? {} : { phase: item.phase }),
          ...(item.status === undefined ? {} : { status: item.status }),
          ...(item.durationMs === undefined ? {} : { durationMs: Number(item.durationMs) }),
          ...(item.error === undefined ? {} : { error: item.error }),
          ...(item.conflicts === undefined ? {} : { conflicts: item.conflicts }),
          ...(item.degradation === undefined ? {} : { degradation: item.degradation }),
          ...(item.incarnation === undefined &&
          item.generation === undefined &&
          item.sequence === undefined
            ? {}
            : {
                detail: {
                  generation: item.generation,
                  incarnation: item.incarnation,
                  sequence: item.sequence,
                },
              }),
          ...(item.tick === undefined
            ? {}
            : {
                tick: {
                  changedTables: item.tick.changedTables,
                  pullAttempted: item.tick.pullAttempted,
                  pushAccepted: item.tick.pushAccepted,
                  pushAttempted: item.tick.pushAttempted,
                  pushConflicts: item.tick.pushConflicts,
                  pushRebases: item.tick.pushRebases,
                  pushFailed: item.tick.pushFailed,
                  pushed: item.tick.pushed,
                  received: item.tick.received,
                  reconnected: item.tick.reconnected,
                  retainedRevisions: item.tick.retainedRevisions,
                  rowsApplied: item.tick.rowsApplied,
                  sent: item.tick.sent,
                  storeJobs: item.tick.storeJobs,
                  pending: item.tick.pending,
                },
              }),
        };
      };
      const currentClient = () => {
        if (!client) throw new Error(`Hosted device ${device} is not open.`);
        return client;
      };
      const bodyField = async (id: string) => {
        const cached = bodyFields.get(id);
        if (cached) return cached;
        const field = await currentClient().doc({
          apply: "documents:bodyApply",
          args: { id },
          capability: "documents:body",
        });
        bodyFields.set(id, field);
        return field;
      };
      const reopenBody = async (id: string) => {
        const field = bodyFields.get(id);
        await field?.close();
        bodyFields.delete(id);
      };
      const openedTextContainer = async (id: string, create: boolean) => {
        const field = await bodyField(id);
        let entry = await field.root.get({ key: "body" });
        if (entry === null && create) {
          const created = await field.group.create((group) => {
            const text = group.container.create("text");
            group.map.assign({ key: "body", target: group.root, value: text });
            return text;
          });
          entry = { value: { id: created.result, kind: "text" } };
        }
        if (entry === null) throw new Error(`Hosted document ${id} body is unavailable.`);
        const value = entry.value;
        if (
          value === null ||
          typeof value !== "object" ||
          !("id" in value) ||
          (value as { kind?: unknown }).kind !== "text"
        ) {
          throw new Error(`Hosted document ${id} body is not a text container.`);
        }
        const ref = value as HostedBodyContainer;
        const text = await field.container.get({ ref });
        if (!text || text.state !== "active") {
          throw new Error(`Hosted document ${id} body text is unavailable.`);
        }
        return { field, ref, text: text.handle };
      };
      const bodySnapshot = async (id: string, create = false) => {
        const opened = await openedTextContainer(id, create);
        const scalarIds: HostedBodyScalar[] = [];
        const texts: string[] = [];
        let cursor: string | null = null;
        do {
          const page = await opened.text.list({ paginationOpts: { cursor, numItems: 64 } });
          for (const run of page.page) {
            texts.push(run.text);
            scalarIds.push(...run.scalarIds);
          }
          cursor = page.isDone ? null : page.continueCursor;
        } while (cursor !== null);
        return { ...opened, scalarIds, text: texts.join("") };
      };
      const currentDevtools = () => {
        if (!devtools) throw new Error(`Hosted device ${device} has no devtools test bridge.`);
        return devtools;
      };
      const revisionEntry = async (
        revision: Record<string, unknown> | null,
      ): Promise<HostedRevEntry | null> => {
        if (!revision) return null;
        return {
          doc: null,
          rev: {
            crdt: Array.isArray(revision.crdt)
              ? revision.crdt.flatMap((entry) => {
                  if (
                    entry === null ||
                    typeof entry !== "object" ||
                    typeof (entry as { field?: unknown }).field !== "string" ||
                    typeof (entry as { hash?: unknown }).hash !== "string" ||
                    typeof (entry as { kind?: unknown }).kind !== "string"
                  )
                    return [];
                  const item = entry as { field: string; hash: string; kind: string };
                  return [item];
                })
              : [],
            deleted: revision.deleted === true,
            groupId: String(revision.groupId),
            origin: String(revision.origin),
            revId: String(revision.revId),
            status: String(revision.status),
            table: String(revision.table),
            rowId: String(revision.rowId),
            updatedTime: Number(revision.createdAt),
            ...(typeof revision.parentRevId === "string"
              ? { parentRevId: revision.parentRevId }
              : {}),
          },
        };
      };
      const rows = async () => {
        if (watchTarget.kind === "document") {
          const [result] = (await currentClient().query("documents:read", {
            id: watchTarget.id,
          })) as HostedDocument[];
          return result && result.title.startsWith(`${runId}:`) ? [result] : [];
        }
        const result = (await currentClient().query("documents:read", {
          limit: queryLimit,
          prefix: runId,
        })) as HostedDocument[];
        return result.filter((row) => row.title.startsWith(`${runId}:`));
      };
      const allDevtoolsRows = async () => {
        const result = await currentDevtools().listTableRows("documents", {
          limit: 200,
        });
        return result?.rows ?? [];
      };
      const devtoolsRows = async () => {
        const rows: HostedDocument[] = [];
        let cursor: string | null = null;
        do {
          const result = await currentDevtools().listTableRows("documents", {
            cursor,
            limit: 1024,
          });
          rows.push(
            ...((result?.rows ?? []).filter((row: HostedDocument) =>
              row.title.startsWith(`${runId}:`),
            ) as HostedDocument[]),
          );
          cursor = result?.cursor ?? null;
        } while (cursor !== null);
        return rows;
      };
      const dirtyHeads = async () => {
        const source = currentDevtools();
        await source.refresh();
        return source.getSnapshot("storage").storage.dirtyHeads ?? [];
      };
      const projections = async () => {
        const source = currentDevtools();
        await source.refresh();
        return source.getSnapshot("storage").storage.projections ?? [];
      };
      const crdtFields = async () => {
        const source = currentDevtools();
        await source.refresh();
        const currentIds = new Set((await rows()).map((row) => row._id));
        return source.getSnapshot("crdt").crdt.fields.filter((field) => {
          return (
            field.table === "documents" &&
            typeof field.rowId === "string" &&
            currentIds.has(field.rowId)
          );
        });
      };
      const idMappings = async () => {
        const source = currentDevtools();
        await source.refresh();
        const currentRows = await rows();
        const currentIds = new Set(currentRows.map((row) => row._id));
        return source.getSnapshot("storage").storage.idMappings.filter((row) => {
          return (
            row.table === "documents" &&
            typeof row.localId === "string" &&
            currentIds.has(row.localId)
          );
        });
      };
      const close = async () => {
        stopWatch?.();
        stopWatch = undefined;
        stopEvents?.();
        stopEvents = undefined;
        devtools?.dispose();
        devtools = undefined;
        await Promise.all([...bodyFields.values()].map((field) => field.close()));
        bodyFields.clear();
        const closing = client;
        client = undefined;
        await closing?.close();
        await delay(1_300);
      };
      const openTimed = async (remoteEnabled: boolean): Promise<HostedOpenTiming> => {
        await close();
        const startedAt = performance.now();
        lastOpenStartedAt = startedAt;
        firstRemoteEventAfterLastOpenMs = null;
        const created = new ConvexEmbeddedClient(
          remoteEnabled ? { url: remoteUrl } : {},
        ) as BrowserClient;
        client = created;
        devtools = createDevtoolsSource(created);
        stopEvents = subscribeToDevtoolsDiagnostics(created, (event) => {
          const summary = summarizeEvent(event);
          pushEvent(summary);
        });
        await created.open();
        startWatch();
        const initialRows = await rows();
        return {
          firstLocalQueryMs: performance.now() - startedAt,
          localRowCount: initialRows.length,
          localTitle:
            initialRows.length === 1 ? initialRows[0]!.title : (initialRows.at(-1)?.title ?? null),
        };
      };
      const open = async (remoteEnabled: boolean) => {
        await openTimed(remoteEnabled);
      };
      const state: HostedDeviceState & {
        connectionState(): {
          local: string;
          localError?: string;
          remote: string;
          remoteError?: string;
        };
      } = {
        connectionState: () => {
          const connection = currentClient().connectionState();
          const remote =
            connection.replication.status === "online"
              ? connection.replication.sync === "idle"
                ? "ready"
                : "connected"
              : connection.replication.status;
          return {
            local: connection.local.status,
            ...(connection.local.error === undefined
              ? {}
              : { localError: connection.local.error.message }),
            remote,
            ...(connection.replication.error === undefined
              ? {}
              : { remoteError: connection.replication.error.message }),
          };
        },
        readBody: async (id) => (await bodySnapshot(id)).text,
        reopenBody,
        writeBody: async (id, body) => {
          const snapshot = await bodySnapshot(id, true);
          const scalars = Array.from(snapshot.text);
          if (
            !Number.isSafeInteger(body.index) ||
            !Number.isSafeInteger(body.delete) ||
            body.index < 0 ||
            body.delete < 0 ||
            body.index > scalars.length ||
            body.index + body.delete > scalars.length
          ) {
            throw new Error(`Hosted document ${id} body splice is out of bounds.`);
          }
          const removed = snapshot.scalarIds.slice(body.index, body.index + body.delete);
          const at =
            body.index === 0
              ? { type: "start" }
              : { type: "after", anchor: snapshot.scalarIds[body.index - 1] };
          if (body.insert.length === 0 && removed.length === 0) return;
          await snapshot.field.group.create((group) => {
            if (removed.length > 0)
              group.text.retract({ scalarIds: removed, target: snapshot.ref.id });
            if (body.insert.length > 0)
              group.text.insert({ at, target: snapshot.ref.id, text: body.insert });
            return null;
          });
        },
        writeDraft: async (id, title) => {
          const [current] = (await currentClient().query("documents:read", {
            id,
          })) as HostedDocument[];
          if (!current) {
            throw new Error(`Hosted device ${device} cannot draft unknown document ${id}.`);
          }
          await currentClient().mutation("documents:write", {
            id,
            splices: [{ delete: current.title.length, index: 0, insert: title }],
          });
        },
        close,
        create: async (title) => {
          const doc = (await currentClient().mutation("documents:write", {
            slug: title,
            title,
          })) as HostedDocument;
          return doc._id;
        },
        allDevtoolsRows,
        crdtFields,
        devtoolsRows,
        dirtyHeads,
        errors,
        events,
        getSnapshot: async (id, revId) =>
          await revisionEntry(
            (await currentClient().query("rev:get", { id, revId })) as Record<
              string,
              unknown
            > | null,
          ),
        one: async () => {
          const current = await rows();
          if (current.length !== 1) {
            throw new Error(
              `Expected one ${runId} document on ${device}, got ${current.length}: ${JSON.stringify(
                {
                  allRows: await allDevtoolsRows(),
                  dirtyHeads: await dirtyHeads(),
                  idMappings: await idMappings(),
                  remoteTickTotals,
                },
              )}`,
            );
          }
          return current[0]!;
        },
        open,
        openTimed,
        firstRemoteEventAfterLastOpenMs: () => firstRemoteEventAfterLastOpenMs,
        idMappings,
        projections,
        remoteTickTotals,
        restoreSnapshot: async (id, revId) => {
          const restored = (await currentClient().mutation("rev:restore", {
            id,
            revId,
          })) as { rev: Record<string, unknown> };
          return await revisionEntry(restored.rev);
        },
        revs: async (id) => {
          const revisions: HostedRevEntry["rev"][] = [];
          let cursor: string | null = null;
          do {
            const result = (await currentClient().query("rev:list", {
              where: { id },
              paginationOpts: { cursor, numItems: 100 },
            })) as {
              continueCursor: string;
              isDone: boolean;
              page: Array<Record<string, unknown>>;
            };
            for (const revision of result.page) {
              const entry = await revisionEntry(revision);
              if (entry) revisions.push(entry.rev);
            }
            cursor = result.isDone ? null : result.continueCursor;
            if (result.isDone) break;
          } while (cursor !== null);
          return revisions;
        },
        rows,
        setWatchDocument: async (id) => {
          watchTarget = id === null ? { kind: "none" } : { kind: "document", id };
          startWatch();
        },
        snapshot: async (id) =>
          await revisionEntry(
            (await currentClient().mutation("rev:create", { id })) as Record<string, unknown>,
          ),
        storageId,
      };
      (
        globalThis as typeof globalThis & {
          __embeddedHostedState?: HostedDeviceState;
        }
      ).__embeddedHostedState = state;
      await state.open(true);
    },
    {
      ...options,
      browserUrl,
      devtoolsUrl: `/@fs${devtoolsDistPath}?hosted=${getTimerTime()}`,
      devtoolsTestUrl: `/@fs${devtoolsTestingDistPath}?hosted=${getTimerTime()}`,
    },
  );
}
