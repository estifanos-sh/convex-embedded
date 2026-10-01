import "./globals";
import { getTimerTime } from "../../../src/lib/time.js";
import { storeWindow } from "../window.js";

type HostedBodyContainer = { id: unknown; kind: "text" };

type HostedBodyScalar = { operationId: unknown; scalarOffset: number };

/**
 * `count` consecutive scalars one insertion wrote, from `scalarOffset`. Waits on main 663bd0a1
 * (scalar selections spelled as runs) landing in the binding the page drives.
 */
type HostedBodyRun = HostedBodyScalar & { count: number };

type HostedBodyText = {
  list(args: { paginationOpts: { cursor: string | null; numItems: number } }): Promise<{
    continueCursor: string;
    isDone: boolean;
    page: Array<{ scalars: HostedBodyRun[]; text: string }>;
  }>;
};

type HostedBodyField = {
  close(): Promise<void>;
  container: {
    get(args: {
      ref: HostedBodyContainer;
    }): Promise<{ handle: HostedBodyText; state: "active" } | { state: "dormant" } | null>;
  };
  author<Result>(
    operations: (group: {
      map: { assign(args: { key: string; target: unknown; value: unknown }): unknown };
      root: unknown;
      text: (() => unknown) & {
        insert(args: { at: unknown; target: unknown; text: string }): unknown;
        retract(args: { scalars: HostedBodyRun[]; target: unknown }): unknown;
      };
    }) => Result,
  ): Promise<{ result: Result }>;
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
    merge: Array<{ field: string; hash: string; kind: string }>;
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

export interface HostedDeviceState {
  close(): Promise<void>;
  connectionState(): { local: string; localError?: string; remote: string; remoteError?: string };
  create(title: string): Promise<string>;
  allDevtoolsRows(): Promise<HostedDocument[]>;
  devtoolsRows(): Promise<HostedDocument[]>;
  idMappings(): Promise<Array<Record<string, unknown>>>;
  readBody(id: string): Promise<string>;
  reopenBody(id: string): Promise<void>;
  errors: string[];
  events: HostedEventSummary[];
  getSnapshot(id: string, revId: string): Promise<HostedRevEntry | null>;
  one(): Promise<HostedDocument>;
  open(remoteEnabled: boolean): Promise<void>;
  remoteTickTotals: HostedRemoteTickTotals;
  restoreSnapshot(id: string, revId: string): Promise<HostedRevEntry | null>;
  revs(id: string): Promise<HostedRevEntry["rev"][]>;
  rows(): Promise<HostedDocument[]>;
  snapshot(id: string): Promise<HostedRevEntry | null>;
  setWatchDocument(id: string | null): Promise<void>;
  storageId: string;
  writeBody(id: string, body: { delete: number; index: number; insert: string }): Promise<void>;
  writeDraft(id: string, title: string): Promise<void>;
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
    async ({ browserUrl, device, initialWatch, queryLimit, remoteUrl, runId, storageId }) => {
      localStorage.setItem("convex-embedded.storageId", storageId);
      const { ConvexEmbeddedClient } = await import(browserUrl);
      type BrowserClient = {
        close(): Promise<void>;
        trace: {
          subscribe(
            listener: (span: {
              attributes: Record<string, unknown>;
              end?: number;
              error?: string;
              name: string;
              start: number;
            }) => void,
          ): () => void;
        };
        connection: {
          get(): {
            local: { error?: { message: string }; status: string };
            replication: { error?: { message: string }; status: string; sync?: string };
          };
          subscribe(
            listener: (state: {
              local: { error?: { message: string }; status: string };
              replication: { error?: { message: string }; status: string; sync?: string };
            }) => void,
          ): () => void;
        };
        devtools: {
          rows(
            table: string,
            cursor: string | null,
          ): Promise<{ cursor: string | null; rows: Array<Record<string, unknown>> }>;
        };
        open(): Promise<void>;
        mutation(name: string, args: Record<string, unknown>): Promise<unknown>;
        doc(options: {
          mutation: string;
          args: { id: string };
          query: string;
        }): Promise<HostedBodyField>;
        query(name: string, args: Record<string, unknown>): Promise<unknown>;
        watch(
          name: string,
          args: Record<string, unknown>,
        ): {
          localQueryResult(): unknown;
          onUpdate(callback: () => void, onError?: (error: unknown) => void): () => void;
        };
      };
      let client: BrowserClient | undefined;
      const bodyFields = new Map<string, HostedBodyField>();
      let stopEvents: (() => void) | undefined;
      let stopConnection: (() => void) | undefined;
      let stopWatch: (() => void) | undefined;
      let watchTarget: HostedWatchTarget =
        initialWatch === "none" ? { kind: "none" } : { kind: "list" };
      const errors: string[] = [];
      const events: HostedEventSummary[] = [];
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
        if (event.tick !== undefined) {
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
      globalThis.__CONVEX_EMBEDDED_DEBUG_LOG__ = (event) => {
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
      const history = new Map<string, () => void>();
      const startWatch = () => {
        stopWatch?.();
        stopWatch = undefined;
        if (!client || watchTarget.kind === "none") return;
        // A watch's args are the pull scope the deployment re-runs, and `documents` declares two
        // merge fields, so an unscoped window over a shared deployment crosses the component's
        // 128-field materialization bound at 65 rows. `prefix` holds the scope inside the run.
        const watch =
          watchTarget.kind === "document"
            ? client.watch("documents:read", { id: watchTarget.id })
            : client.watch("documents:read", { limit: queryLimit, prefix: runId });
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
      const summarizeEvent = (item: {
        attributes: Record<string, unknown>;
        end?: number;
        error?: string;
        name: string;
        start: number;
      }): HostedEventSummary => {
        const attributes = item.attributes;
        const number = (key: string) =>
          typeof attributes[key] === "number" ? (attributes[key] as number) : undefined;
        return {
          type: "span",
          name: item.name,
          ...(item.end === undefined ? {} : { durationMs: item.end - item.start }),
          ...(item.error === undefined ? {} : { error: item.error }),
          ...(item.name !== "remote.tick" || item.end === undefined
            ? {}
            : {
                tick: {
                  pullAttempted: number("pull.attempted"),
                  pushAccepted: number("push.accepted"),
                  pushAttempted: number("push.attempted"),
                  pushConflicts: number("push.conflicts"),
                  pushRebases: number("push.rebases"),
                  pushFailed: number("push.failed"),
                  pushed: number("pushed"),
                  received: number("received"),
                  reconnected: attributes.reconnected === true,
                  retainedRevisions: number("retained_revisions"),
                  rowsApplied: number("rows_applied"),
                  sent: number("sent"),
                  storeJobs: number("store.jobs"),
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
          mutation: "documents:updateBody",
          args: { id },
          query: "documents:body",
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
          const created = await field.author((group) => {
            const text = group.text();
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
            for (const span of run.scalars)
              for (let index = 0; index < span.count; index++)
                scalarIds.push({
                  operationId: span.operationId,
                  scalarOffset: span.scalarOffset + index,
                });
          }
          cursor = page.isDone ? null : page.continueCursor;
        } while (cursor !== null);
        return { ...opened, scalarIds, text: texts.join("") };
      };
      const revisionEntry = async (
        revision: Record<string, unknown> | null,
      ): Promise<HostedRevEntry | null> => {
        if (!revision) return null;
        return {
          doc: null,
          rev: {
            merge: Array.isArray(revision.merge)
              ? revision.merge.flatMap((entry) => {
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
      const hostedRows = (rows: Array<Record<string, unknown>>): HostedDocument[] =>
        rows.flatMap(({ _creationTime, _id, slug, title, updatedAt }) =>
          typeof _creationTime === "number" &&
          typeof _id === "string" &&
          typeof slug === "string" &&
          typeof title === "string" &&
          typeof updatedAt === "number"
            ? [{ _creationTime, _id, slug, title, updatedAt }]
            : [],
        );
      const allDevtoolsRows = async () =>
        hostedRows((await storeWindow(currentClient()).rows("documents", null)).rows);
      const devtoolsRows = async () => {
        const rows: HostedDocument[] = [];
        let cursor: string | null = null;
        do {
          const page = await storeWindow(currentClient()).rows("documents", cursor);
          rows.push(...hostedRows(page.rows).filter((row) => row.title.startsWith(`${runId}:`)));
          cursor = page.cursor;
        } while (cursor !== null);
        return rows;
      };
      const idMappings = async () => {
        const currentIds = new Set((await rows()).map((row) => row._id));
        const page = await storeWindow(currentClient()).rows("_id_mappings", null);
        return page.rows.filter(
          (row) =>
            row.table === "documents" &&
            typeof row.localId === "string" &&
            currentIds.has(row.localId),
        );
      };
      const close = async () => {
        stopWatch?.();
        stopWatch = undefined;
        stopEvents?.();
        stopEvents = undefined;
        stopConnection?.();
        stopConnection = undefined;
        await Promise.all([...bodyFields.values()].map((field) => field.close()));
        bodyFields.clear();
        for (const stop of history.values()) stop();
        history.clear();
        const closing = client;
        client = undefined;
        await closing?.close();
        await delay(1_300);
      };
      const open = async (remoteEnabled: boolean) => {
        const created = new ConvexEmbeddedClient(
          remoteEnabled ? { url: remoteUrl } : {},
        ) as BrowserClient;
        client = created;
        stopEvents = created.trace.subscribe((event) => {
          if (event.end === undefined) return;
          const summary = summarizeEvent(event);
          pushEvent(summary);
        });
        let previousStatus: string | undefined;
        const observeConnection = (state: ReturnType<BrowserClient["connection"]["get"]>) => {
          const replication = state.replication;
          const status =
            replication.status === "online"
              ? replication.sync === "idle"
                ? "idle"
                : "connected"
              : replication.status;
          if (status === previousStatus) return;
          previousStatus = status;
          pushEvent({ type: "remote", status });
        };
        stopConnection = created.connection.subscribe(observeConnection);
        observeConnection(created.connection.get());
        await created.open();
        startWatch();
      };
      const state: HostedDeviceState = {
        connectionState: () => {
          const connection = currentClient().connection.get();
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
          await snapshot.field.author((group) => {
            if (removed.length > 0)
              group.text.retract({
                scalars: removed.map((scalar) => ({ ...scalar, count: 1 })),
                target: snapshot.ref.id,
              });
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
        devtoolsRows,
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
                  idMappings: await idMappings(),
                  remoteTickTotals,
                },
              )}`,
            );
          }
          return current[0]!;
        },
        open,
        idMappings,
        remoteTickTotals,
        restoreSnapshot: async (id, revId) => {
          return await revisionEntry(
            (await currentClient().mutation("rev:restore", { id, revId })) as Record<
              string,
              unknown
            >,
          );
        },
        revs: async (id) => {
          // A device holds a row's history once its app watches it: the page that reads the
          // revisions is what pulls them.
          if (client && !history.has(id)) {
            const watch = client.watch("rev:list", {
              where: { id },
              paginationOpts: { cursor: null, numItems: 64 },
            });
            history.set(
              id,
              watch.onUpdate(() => undefined),
            );
          }
          const revisions: HostedRevEntry["rev"][] = [];
          let cursor: string | null = null;
          do {
            const result = (await currentClient().query("rev:list", {
              where: { id },
              paginationOpts: { cursor, numItems: 64 },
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
      globalThis.__embeddedHostedState = state;
      await state.open(true);
    },
    {
      ...options,
      browserUrl,
    },
  );
}
