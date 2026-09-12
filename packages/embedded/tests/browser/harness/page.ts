import { getTimerTime } from "../../../src/lib/time.js";

import { devtoolsDistPath, devtoolsTestingDistPath } from "../../config/paths.js";
import type {
  BrowserLatencyBenchResult,
  BrowserLatencyBenchSample,
  BrowserLatencyBenchScenario,
  BrowserScaleBenchSample,
  BrowserScalePageState,
  HostedDeviceState,
  HostedDocument,
  HostedEventSummary,
  HostedOpenTiming,
  HostedRemoteTickTotals,
  HostedRevEntry,
  HostedWatchTarget,
} from "../../bench/harness/types.js";

const disallowedBrowserRuntimeError =
  /leader became unresponsive|worker request|timed out|document write failed/i;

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

export interface EmbeddedPageState {
  channel: string;
  client: {
    doc: { write(table: string, id: string, fields: Record<string, unknown>): Promise<void> };
    mutation(name: string, args: Record<string, unknown>): Promise<unknown>;
    query(name: string, args: Record<string, unknown>): Promise<unknown>;
  };
  errors: string[];
  updates: Array<Array<{ text: string }>>;
  writeDocument(body: string): Promise<void>;
}

export async function installEmbeddedPage(
  page: import("playwright").Page,
  url: string,
  browserUrl: string,
  channel: string,
  options: { clearStorageId?: boolean; initialQuery?: boolean } = {},
): Promise<void> {
  await page.goto(url);
  if (options.clearStorageId) {
    await page.evaluate(() => localStorage.removeItem("convex-embedded.storageId"));
  }
  await page.evaluate(
    async ({ browserUrl, channel, initialQuery, storageId }) => {
      if (storageId) localStorage.setItem("convex-embedded.storageId", storageId);
      (
        globalThis as typeof globalThis & {
          __CONVEX_EMBEDDED_DEBUG_LOG__?: (event: unknown) => void;
        }
      ).__CONVEX_EMBEDDED_DEBUG_LOG__ = (event) => {
        void fetch(
          `/__convex_embedded_browser_log?entry=${encodeURIComponent(
            JSON.stringify({
              detail: event,
              now: Math.trunc(performance.now()),
              phase: "multipage:debug",
              runtime: performance.now(),
              url: location.href,
            }),
          )}`,
        ).catch(() => undefined);
      };
      const { ConvexEmbeddedClient } = await import(browserUrl);
      const client = new ConvexEmbeddedClient();
      await client.open();
      const errors: string[] = [];
      const updates: Array<Array<{ text: string }>> = [];
      let observedData = false;
      const formatError = (error: unknown) =>
        error instanceof Error ? `${error.name}: ${error.message}` : String(error);
      const writeDocument = async (text: string) => {
        const title = `${channel}:${text}`;
        const row = (await client.mutation("documents:write", {
          slug: title,
          title,
        })) as { _id: string };
        await client.mutation("documents:write", {
          id: row._id,
          updatedAt: Math.trunc(performance.now()),
        });
      };
      const pushRows = (rows: Array<{ title: string }>) => {
        const scopedRows = rows
          .filter((row) => row.title.startsWith(`${channel}:`))
          .map((row) => ({ text: row.title.slice(channel.length + 1) }));
        if (observedData && scopedRows.length === 0) {
          errors.push("observed empty query result after data had existed");
        }
        if (scopedRows.length > 0) observedData = true;
        updates.push(scopedRows);
      };
      if (initialQuery) {
        try {
          pushRows((await client.query("documents:read", {})) as Array<{ title: string }>);
        } catch (error) {
          errors.push(formatError(error));
          throw error;
        }
      }
      const watch = client.watchQuery("documents:read", {});
      watch.onUpdate(
        () => {
          pushRows((watch.localQueryResult() ?? []) as Array<{ title: string }>);
        },
        (error: unknown) => errors.push(formatError(error)),
      );
      (globalThis as typeof globalThis & { __embeddedPageState?: unknown }).__embeddedPageState = {
        channel,
        client,
        errors,
        updates,
        writeDocument,
      };
    },
    {
      browserUrl,
      channel,
      initialQuery: options.initialQuery ?? true,
      storageId: `browser-command-${channel}`,
    },
  );
}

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

export async function installBrowserScalePage(
  page: import("playwright").Page,
  url: string,
  browserUrl: string,
  options: { prefix: string; queryLimit: number; storageId: string },
): Promise<void> {
  await page.goto(
    `${url}?scale=${encodeURIComponent(`${getTimerTime()}-${Math.random().toString(36).slice(2)}`)}`,
  );
  await page.evaluate(
    async ({ browserUrl, prefix, queryLimit, storageId }) => {
      localStorage.setItem("convex-embedded.storageId", storageId);
      const { ConvexEmbeddedClient } = await import(browserUrl);
      const client = new ConvexEmbeddedClient();
      await client.open();
      const waiters = new Set<() => void>();
      let latestTitles: string[] = [];
      let updateCount = 0;
      const delay = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
      const documentFields = (title: string) => {
        const now = Math.trunc(performance.now());
        return {
          slug: `scale-${now.toString(36)}-${Math.random().toString(36).slice(2)}`,
          title,
          updatedAt: now,
        };
      };
      const summarize = (values: number[]): BrowserScaleBenchSample => {
        const sorted = [...values].sort((a, b) => a - b);
        const sum = sorted.reduce((total, value) => total + value, 0);
        const percentile = (percent: number) =>
          sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * percent) - 1)] ?? 0;
        return {
          max: sorted[sorted.length - 1] ?? 0,
          mean: sum / Math.max(1, sorted.length),
          min: sorted[0] ?? 0,
          p50: percentile(0.5),
          p90: percentile(0.9),
          p95: percentile(0.95),
          p99: percentile(0.99),
          samples: values.length,
        };
      };
      const refreshTitles = () => {
        const rows = (watch.localQueryResult() ?? []) as Array<{ title: string }>;
        latestTitles = rows.filter((row) => row.title.startsWith(prefix)).map((row) => row.title);
      };
      const waitFor = async (condition: () => boolean, label: string, timeoutMs = 15_000) => {
        const deadline = performance.now() + timeoutMs;
        while (performance.now() < deadline) {
          if (condition()) return;
          let waiter: (() => void) | undefined;
          await Promise.race([
            delay(25),
            new Promise<void>((resolve) => {
              waiter = () => {
                if (waiter) waiters.delete(waiter);
                resolve();
              };
              waiters.add(waiter);
            }),
          ]);
          if (waiter) waiters.delete(waiter);
        }
        throw new Error(`Timed out waiting for ${label}`);
      };
      const watch = client.watchQuery("documents:read", { limit: queryLimit });
      const stop = watch.onUpdate(() => {
        updateCount += 1;
        refreshTitles();
        const pending = [...waiters];
        waiters.clear();
        for (const waiter of pending) waiter();
      });
      await waitFor(() => Array.isArray(watch.localQueryResult()), "initial scale watch");
      refreshTitles();

      const run = async (durationMs: number) => {
        const created = (await client.mutation(
          "documents:write",
          documentFields(`${prefix}seed`),
        )) as { _id: string };
        await waitFor(() => latestTitles.includes(`${prefix}seed`), "seed document fanout");

        const writeSamples: number[] = [];
        const deadline = performance.now() + durationMs;
        let fanoutWrites = 0;
        let finalTitle = `${prefix}seed`;
        do {
          fanoutWrites += 1;
          const previousTitle = finalTitle;
          finalTitle = `${prefix}fanout-${fanoutWrites}`;
          const startedAt = performance.now();
          await client.mutation("documents:write", {
            id: created._id,
            splices: [{ index: 0, delete: previousTitle.length, insert: finalTitle }],
          });
          writeSamples.push(performance.now() - startedAt);
        } while (performance.now() < deadline);
        await waitFor(() => latestTitles.includes(finalTitle), "primary final fanout");

        return {
          fanoutWrites,
          finalTitle,
          writeMs: summarize(writeSamples),
        };
      };
      const state: BrowserScalePageState = {
        get latestTitle() {
          return latestTitles.at(-1) ?? null;
        },
        get updateCount() {
          return updateCount;
        },
        run,
        waitForTitle: (title) => waitFor(() => latestTitles.includes(title), title),
      };
      (
        globalThis as typeof globalThis & {
          __embeddedBrowserScale?: BrowserScalePageState;
        }
      ).__embeddedBrowserScale = state;
      (
        globalThis as typeof globalThis & {
          __embeddedBrowserScaleDispose?: () => Promise<void>;
        }
      ).__embeddedBrowserScaleDispose = async () => {
        stop();
        await client.close();
      };
    },
    { ...options, browserUrl },
  );
}

export async function installBrowserBenchPage(
  page: import("playwright").Page,
  url: string,
  browserUrl: string,
  scenario: BrowserLatencyBenchScenario,
  role: "primary" | "secondary",
): Promise<void> {
  const queryLimit = 64;
  await page.goto(
    `${url}?bench=${encodeURIComponent(`${role}-${getTimerTime()}-${Math.random()}`)}`,
  );
  await page.evaluate(
    async ({ browserUrl, devtoolsTestUrl, devtoolsUrl, queryLimit, role, scenario, storageId }) => {
      localStorage.setItem("convex-embedded.storageId", storageId);
      const devtoolsEnabled = scenario.devtoolsOpen && role === "primary";
      const [{ ConvexEmbeddedClient }, devtoolsModule, devtoolsTestModule] = await Promise.all([
        import(browserUrl),
        devtoolsEnabled ? import(devtoolsUrl) : Promise.resolve(undefined),
        devtoolsEnabled ? import(devtoolsTestUrl) : Promise.resolve(undefined),
      ]);
      const client = new ConvexEmbeddedClient();
      const operations: Array<{
        durationMs?: number;
        kind: string;
        name: string;
        phase: string;
        status: string;
        timing?: {
          commitMs: number;
          notifyMs: number;
          totalMs: number;
        };
      }> = [];
      const formatError = (error: unknown) =>
        error instanceof Error ? `${error.name}: ${error.message}` : String(error);
      let devtoolsMountError: string | undefined;
      let mounted: { unmount?: () => void } | undefined;
      if (devtoolsEnabled) {
        try {
          if (!devtoolsModule || !devtoolsTestModule)
            throw new Error("The devtools diagnostic scenario did not load its source.");
          const source = (
            devtoolsModule as {
              createEmbeddedDevtoolsSource(this: void, client: unknown): { dispose(): void };
            }
          ).createEmbeddedDevtoolsSource(client);
          const subscribeToDevtoolsDiagnostics = (
            devtoolsTestModule as {
              subscribeToDevtoolsDiagnostics(
                this: void,
                client: unknown,
                listener: (event: unknown) => void,
              ): () => void;
            }
          ).subscribeToDevtoolsDiagnostics;
          const stopEvents = subscribeToDevtoolsDiagnostics(client, (event) => {
            const operation = event as {
              durationMs?: number;
              kind?: string;
              name?: string;
              phase?: string;
              status?: string;
              timing?: { commitMs: number; notifyMs: number; totalMs: number };
              type?: string;
            };
            if (operation.type === "operation") {
              operations.push({
                durationMs: operation.durationMs,
                kind: operation.kind ?? "",
                name: operation.name ?? "",
                phase: operation.phase ?? "",
                status: operation.status ?? "",
                timing: operation.timing,
              });
            }
          });
          mounted = {
            unmount: () => {
              stopEvents();
              source.dispose();
            },
          };
        } catch (error) {
          devtoolsMountError = formatError(error);
        }
      }
      await client.open();
      const watchers: Array<() => void> = [];
      const prefix = `${storageId}:`;
      const delay = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
      const waitFor = async (assertion: () => void | Promise<void>, timeoutMs = 10_000) => {
        const deadline = performance.now() + timeoutMs;
        let lastError: unknown;
        while (performance.now() < deadline) {
          try {
            await assertion();
            return;
          } catch (error) {
            lastError = error;
            await delay(25);
          }
        }
        throw lastError;
      };
      const documentFields = (title: string) => {
        const now = Math.trunc(performance.now());
        return {
          slug: `document-${now.toString(36)}-${Math.random().toString(36).slice(2)}`,
          title,
          updatedAt: now,
        };
      };
      const writeDocument = async (title: string) => {
        return (await client.mutation("documents:write", documentFields(title))) as {
          _id: string;
          title: string;
        };
      };
      const queryRows = async () => {
        const rows = (await client.query("documents:read", { limit: queryLimit })) as Array<{
          _id: string;
          title: string;
        }>;
        return rows.filter((row) => row.title.startsWith(prefix));
      };
      const startWatch = async () => {
        const watch = client.watchQuery("documents:read", { limit: queryLimit });
        const stop = watch.onUpdate(() => undefined);
        watchers.push(stop);
        await waitFor(() => {
          const result = (watch.localQueryResult() ?? []) as Array<{ title: string }>;
          if (!Array.isArray(result)) throw new Error("watch result is not ready");
        });
      };
      if (scenario.watchActive) await startWatch();
      if (role === "secondary" && scenario.tabs === "two") await startWatch();

      const summarize = (values: number[]) => {
        const sorted = [...values].sort((a, b) => a - b);
        const sum = sorted.reduce((total, value) => total + value, 0);
        const percentile = (percent: number) =>
          sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * percent) - 1)] ?? 0;
        return {
          max: sorted[sorted.length - 1] ?? 0,
          mean: sum / Math.max(1, sorted.length),
          min: sorted[0] ?? 0,
          p50: percentile(0.5),
          p90: percentile(0.9),
        };
      };
      const timeMutation = async (
        operation: string,
        run: () => Promise<unknown>,
      ): Promise<BrowserLatencyBenchSample> => {
        const before = operations.length;
        const startedAt = performance.now();
        await run();
        const measuredMs = performance.now() - startedAt;
        const event = operations
          .slice(before)
          .find((entry) => entry.kind === "mutation" && entry.phase === "finish");
        if (!devtoolsEnabled) {
          return {
            commitMs: 0,
            envelopeMs: measuredMs,
            measuredMs,
            notifyMs: 0,
            operation,
            outsideRuntimeMs: measuredMs,
            totalRuntimeMs: 0,
          };
        }
        if (!event || event.status !== "success" || !event.timing) {
          throw new Error(`missing mutation timing event for ${operation}`);
        }
        return {
          commitMs: event.timing.commitMs,
          envelopeMs: event.durationMs ?? 0,
          measuredMs,
          notifyMs: event.timing.notifyMs,
          operation,
          outsideRuntimeMs: (event.durationMs ?? 0) - event.timing.totalMs,
          totalRuntimeMs: event.timing.totalMs,
        };
      };
      const run = async (
        activeScenario: BrowserLatencyBenchScenario,
        iterations: number,
        warmups: number,
        latencyP90BudgetMs: number,
      ): Promise<BrowserLatencyBenchResult> => {
        const seedStartedAt = performance.now();
        const seeded: Array<{ _id: string; title: string }> = [];
        for (let index = 0; index < activeScenario.rowCount; index += 1) {
          seeded.push(await writeDocument(`${prefix}seed-${index}`));
        }
        const seedMs = performance.now() - seedStartedAt;
        for (const seed of seeded) {
          const rows = (await client.query("documents:read", { id: seed._id })) as Array<{
            _id: string;
            title: string;
          }>;
          if (rows.length !== 1 || rows[0]?._id !== seed._id || rows[0]?.title !== seed.title) {
            throw new Error(`seeded document ${seed._id} was not readable`);
          }
        }
        let rows = await queryRows();
        for (let index = 0; index < warmups; index += 1) {
          await writeDocument(`${prefix}warmup-${index}`);
        }
        rows = await queryRows();
        const samples: BrowserLatencyBenchSample[] = [];
        for (let index = 0; index < iterations; index += 1) {
          samples.push(
            await timeMutation("documents:write", () => writeDocument(`${prefix}sample-${index}`)),
          );
        }
        rows = await queryRows();
        const summaries = {
          commitMs: summarize(samples.map((sample) => sample.commitMs)),
          envelopeMs: summarize(samples.map((sample) => sample.envelopeMs)),
          measuredMs: summarize(samples.map((sample) => sample.measuredMs)),
          notifyMs: summarize(samples.map((sample) => sample.notifyMs)),
          outsideRuntimeMs: summarize(samples.map((sample) => sample.outsideRuntimeMs)),
          totalRuntimeMs: summarize(samples.map((sample) => sample.totalRuntimeMs)),
        };
        const suspicious: string[] = [];
        const expectedRows = Math.min(queryLimit, activeScenario.rowCount + warmups + iterations);
        if (rows.length !== expectedRows) {
          suspicious.push(
            `observedRows=${rows.length} differs from expected bounded list=${expectedRows}`,
          );
        }
        if (
          devtoolsEnabled &&
          summaries.outsideRuntimeMs.p90 > Math.max(4, summaries.totalRuntimeMs.p90 * 2)
        ) {
          suspicious.push(
            `outsideRuntime p90 ${summaries.outsideRuntimeMs.p90.toFixed(2)}ms dominates runtime p90 ${summaries.totalRuntimeMs.p90.toFixed(2)}ms`,
          );
        }
        if (summaries.measuredMs.p90 > latencyP90BudgetMs) {
          suspicious.push(
            `measured p90 ${summaries.measuredMs.p90.toFixed(2)}ms exceeds browser latency budget ${latencyP90BudgetMs}ms`,
          );
        }
        if (summaries.envelopeMs.p90 > 16) {
          suspicious.push(
            `envelope p90 ${summaries.envelopeMs.p90.toFixed(2)}ms exceeds one frame`,
          );
        }
        if (devtoolsEnabled && devtoolsMountError) {
          suspicious.push(`devtools mount failed in isolated page: ${devtoolsMountError}`);
        }
        return {
          ...activeScenario,
          observedRows: rows.length,
          samples,
          seedMs,
          summaries,
          suspicious,
        };
      };
      (
        globalThis as typeof globalThis & {
          __embeddedBrowserBench?: unknown;
        }
      ).__embeddedBrowserBench = { run };
      (
        globalThis as typeof globalThis & {
          __embeddedBrowserBenchDispose?: () => Promise<void>;
        }
      ).__embeddedBrowserBenchDispose = async () => {
        for (const stop of watchers) stop();
        mounted?.unmount?.();
        await client.close();
      };
    },
    {
      browserUrl,
      devtoolsUrl: `/@fs${devtoolsDistPath}?bench=${getTimerTime()}`,
      devtoolsTestUrl: `/@fs${devtoolsTestingDistPath}?bench=${getTimerTime()}`,
      queryLimit,
      role,
      scenario,
      storageId: `browser-bench-${getTimerTime()}-${Math.random().toString(36).slice(2)}`,
    },
  );
}

export function observePageFailures(page: import("playwright").Page, failures: string[]): void {
  page.on("console", (message) => {
    const text = message.text();
    if (text.startsWith("Convex functions should not be imported in the browser.")) return;
    if (message.type() === "error" || disallowedBrowserRuntimeError.test(text)) {
      failures.push(`[console:${message.type()}] ${text}`);
    }
  });
  page.on("pageerror", (error) => {
    if (/worker was terminated during page teardown/i.test(error.message)) return;
    failures.push(`[pageerror] ${error.message}`);
  });
}

export async function sendPageMessage(
  page: import("playwright").Page,
  body: string,
  expected: Set<string>,
): Promise<void> {
  await page.evaluate(async (body) => {
    const state = (
      globalThis as typeof globalThis & {
        __embeddedPageState: EmbeddedPageState;
      }
    ).__embeddedPageState;
    await state.writeDocument(body);
  }, body);
  expected.add(body);
}

export async function waitForPageBodies(
  pages: import("playwright").Page[],
  expected: Set<string>,
): Promise<void> {
  const bodies = [...expected];
  await Promise.all(
    pages.map((page) =>
      page.waitForFunction(
        (expectedBodies) => {
          const state = (
            globalThis as typeof globalThis & {
              __embeddedPageState?: EmbeddedPageState;
            }
          ).__embeddedPageState;
          const latest = state?.updates.at(-1) ?? [];
          const actual = new Set(latest.map((row) => row.text));
          return expectedBodies.every((body) => actual.has(body));
        },
        bodies,
        { timeout: 15_000 },
      ),
    ),
  );
}

export async function assertNoPageFailures(
  pages: import("playwright").Page[],
  failures: string[],
): Promise<void> {
  const stateErrors = (
    await Promise.all(
      pages.map((page) =>
        page.evaluate(() => {
          const state = (
            globalThis as typeof globalThis & {
              __embeddedPageState?: EmbeddedPageState;
            }
          ).__embeddedPageState;
          return state?.errors ?? [];
        }),
      ),
    )
  ).flat();
  const allFailures = [...failures, ...stateErrors];
  if (allFailures.length > 0) {
    throw new Error(`Browser multi-page stress observed failures:\n${allFailures.join("\n")}`);
  }
}
