import { setTimeout as sleep } from "node:timers/promises";

import { getTimerTime } from "../../../src/lib/time.js";
import { installHostedDevicePage } from "./hostedPage.js";
import type {
  HostedDeviceState,
  HostedDeviceStatus,
  HostedDocument,
  HostedOpenTiming,
  HostedRemoteTickTotals,
  HostedRevEntry,
} from "./hostedPage.js";

export class HostedWaitError extends Error {
  constructor(
    label: string,
    readonly lastState: unknown,
  ) {
    super(JSON.stringify({ label, lastState }));
    this.name = "HostedWaitError";
  }
}

export async function assertHostedRemoteReachable(
  remoteUrl: string,
  timeoutMs: number,
): Promise<void> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  try {
    await fetch(remoteUrl, { method: "GET", signal: controller.signal });
  } catch (error) {
    const message = error instanceof Error ? `${error.name}: ${error.message}` : String(error);
    throw new Error(
      `Hosted remote ${remoteUrl} is not reachable. Start the Convex backend in another process before running browser hosted tests. ${message}`,
    );
  } finally {
    clearTimeout(timer);
  }
}

export async function installHostedDevices(
  pages: import("playwright").Page[],
  installedPages: import("playwright").Page[],
  labels: string[],
  pageUrl: string,
  browserUrl: string,
  options: { queryLimit: number; remoteUrl: string; runId: string },
): Promise<void> {
  await Promise.all(
    pages.map(async (page, index) => {
      await installHostedDevicePage(page, pageUrl, browserUrl, {
        ...options,
        device: labels[index]!,
        storageId: `${options.runId}-${labels[index]}`,
      });
      installedPages.push(page);
    }),
  );
}

export async function closeHostedPages(
  installedPages: import("playwright").Page[],
  pages: import("playwright").Page[],
  contexts: import("playwright").BrowserContext[],
): Promise<void> {
  await Promise.all(installedPages.map((page) => hostedClose(page))).catch(() => undefined);
  await Promise.all(pages.map((page) => page.close())).catch(() => undefined);
  await Promise.all(contexts.map((context) => context.close())).catch(() => undefined);
}

export async function hostedOpen(
  page: import("playwright").Page,
  remoteEnabled: boolean,
): Promise<void> {
  await page.evaluate(async (remoteEnabled) => {
    const state = (
      globalThis as typeof globalThis & {
        __embeddedHostedState: HostedDeviceState;
      }
    ).__embeddedHostedState;
    await state.open(remoteEnabled);
  }, remoteEnabled);
}

export async function hostedOpenTimed(
  page: import("playwright").Page,
  remoteEnabled: boolean,
): Promise<HostedOpenTiming> {
  return await page.evaluate(async (remoteEnabled) => {
    const state = (
      globalThis as typeof globalThis & {
        __embeddedHostedState: HostedDeviceState;
      }
    ).__embeddedHostedState;
    return await state.openTimed(remoteEnabled);
  }, remoteEnabled);
}

export async function hostedWatchDocument(
  page: import("playwright").Page,
  id: string | null,
): Promise<void> {
  await page.evaluate(async (id) => {
    const state = (
      globalThis as typeof globalThis & {
        __embeddedHostedState: HostedDeviceState;
      }
    ).__embeddedHostedState;
    await state.setWatchDocument(id);
  }, id);
}

export async function hostedClose(page: import("playwright").Page): Promise<void> {
  await page
    .evaluate(async () => {
      const state = (
        globalThis as typeof globalThis & {
          __embeddedHostedState?: HostedDeviceState;
        }
      ).__embeddedHostedState;
      await state?.close();
    })
    .catch(() => undefined);
}

export async function hostedCreate(
  page: import("playwright").Page,
  title: string,
): Promise<string> {
  return await page.evaluate(async (title) => {
    const state = (
      globalThis as typeof globalThis & {
        __embeddedHostedState: HostedDeviceState;
      }
    ).__embeddedHostedState;
    return await state.create(title);
  }, title);
}

export async function hostedDraftWrite(
  page: import("playwright").Page,
  id: string,
  title: string,
): Promise<void> {
  await page.evaluate(
    async ({ id, title }) => {
      const state = (
        globalThis as typeof globalThis & {
          __embeddedHostedState: HostedDeviceState;
        }
      ).__embeddedHostedState;
      await state.writeDraft(id, title);
    },
    { id, title },
  );
}

export async function hostedBodyWrite(
  page: import("playwright").Page,
  id: string,
  body: { delete: number; index: number; insert: string },
): Promise<void> {
  await page.evaluate(
    async ({ id, body }) => {
      const state = (
        globalThis as typeof globalThis & {
          __embeddedHostedState: HostedDeviceState;
        }
      ).__embeddedHostedState;
      await state.writeBody(id, body);
    },
    { id, body },
  );
}

export async function hostedReopenBody(page: import("playwright").Page): Promise<void> {
  await page.evaluate(async () => {
    const state = (globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState })
      .__embeddedHostedState;
    await state.reopenBody((await state.one())._id);
  });
}

type HostedRevisionOperation = "get" | "restore" | "snapshot";

async function hostedRevision(
  page: import("playwright").Page,
  operation: HostedRevisionOperation,
  id: string,
  revId?: string,
): Promise<HostedRevEntry | null> {
  return await page.evaluate(
    async ({ id, operation, revId }) => {
      const state = (
        globalThis as typeof globalThis & {
          __embeddedHostedState: HostedDeviceState;
        }
      ).__embeddedHostedState;
      if (operation === "snapshot") return await state.snapshot(id);
      if (revId === undefined) throw new Error("Hosted revision operation requires a revision id.");
      return operation === "get"
        ? await state.getSnapshot(id, revId)
        : await state.restoreSnapshot(id, revId);
    },
    { id, operation, revId },
  );
}

export async function hostedSnapshot(
  page: import("playwright").Page,
  id: string,
): Promise<HostedRevEntry | null> {
  return await hostedRevision(page, "snapshot", id);
}

export async function hostedGetSnapshot(
  page: import("playwright").Page,
  id: string,
  revId: string,
): Promise<HostedRevEntry | null> {
  return await hostedRevision(page, "get", id, revId);
}

export async function hostedRestoreSnapshot(
  page: import("playwright").Page,
  id: string,
  revId: string,
): Promise<HostedRevEntry | null> {
  return await hostedRevision(page, "restore", id, revId);
}

export async function hostedOne(page: import("playwright").Page): Promise<HostedDocument> {
  return await page.evaluate(async () => {
    const state = (
      globalThis as typeof globalThis & {
        __embeddedHostedState: HostedDeviceState;
      }
    ).__embeddedHostedState;
    return await state.one();
  });
}

export async function hostedStatus(
  page: import("playwright").Page,
  skipRevList = false,
): Promise<HostedDeviceStatus> {
  return await page.evaluate(async (skipRevList) => {
    const state = (
      globalThis as typeof globalThis & {
        __embeddedHostedState: HostedDeviceState;
      }
    ).__embeddedHostedState;
    const rows = await state.rows();
    const allDevtoolsRows = await state.allDevtoolsRows();
    const crdtFields = await state.crdtFields();
    const devtoolsRows = await state.devtoolsRows();
    const dirtyHeads = await state.dirtyHeads();
    const idMappings = await state.idMappings();
    const projections = await state.projections();
    const revs: HostedDeviceStatus["revs"] = {};
    if (!skipRevList) {
      for (const row of rows) {
        try {
          revs[row._id] = await state.revs(row._id);
        } catch (error) {
          revs[row._id] = {
            error: error instanceof Error ? `${error.name}: ${error.message}` : String(error),
          };
        }
      }
    }
    return {
      allDevtoolsRows,
      crdtFields,
      devtoolsRows,
      dirtyHeads,
      errors: [...state.errors],
      events: [...state.events],
      idMappings,
      projections,
      remoteTickTotals: { ...state.remoteTickTotals },
      revs,
      rows,
      firstRemoteEventAfterLastOpenMs: state.firstRemoteEventAfterLastOpenMs(),
      storageId: state.storageId,
    };
  }, skipRevList);
}

export async function waitForHostedPushSettlement(
  page: import("playwright").Page,
  before: HostedRemoteTickTotals,
  label: string,
  timeoutMs: number,
): Promise<void> {
  const result = await waitForHostedCondition(label, timeoutMs, async () => {
    const status = await hostedStatus(page, true);
    const accepted = status.remoteTickTotals.pushAccepted > before.pushAccepted;
    const failed = status.remoteTickTotals.pushFailed > before.pushFailed;
    return {
      detail: hostedWaitDetail(label, status),
      done: accepted || failed,
      value: { accepted, failed },
    };
  });
  if (!result.accepted) throw new Error(`${label} failed.`);
}

export async function waitForHostedPull(
  page: import("playwright").Page,
  before: number,
  label: string,
  timeoutMs: number,
): Promise<void> {
  await waitForHostedCondition(label, timeoutMs, async () => {
    const status = await hostedStatus(page, true);
    return {
      detail: hostedWaitDetail(label, status),
      done: status.remoteTickTotals.pullAttempted > before,
      value: undefined,
    };
  });
}

export async function hostedRevs(
  page: import("playwright").Page,
  id: string,
): Promise<HostedRevEntry["rev"][]> {
  return await page.evaluate(async (id) => {
    const state = (
      globalThis as typeof globalThis & {
        __embeddedHostedState: HostedDeviceState;
      }
    ).__embeddedHostedState;
    return await state.revs(id);
  }, id);
}

async function waitForHostedRow(
  page: import("playwright").Page,
  title: string | undefined,
  label: string,
  timeoutMs: number,
  select: (status: HostedDeviceStatus) => HostedDocument | undefined,
): Promise<HostedDocument> {
  return await waitForHostedCondition(label, timeoutMs, async () => {
    const status = await hostedStatus(page);
    assertHostedStatus(status);
    const row = select(status);
    return {
      detail: hostedWaitDetail(title ?? "<any>", status),
      done: title === undefined ? row !== undefined : row?.title === title,
      value: row!,
    };
  });
}

export async function waitForHostedTitle(
  page: import("playwright").Page,
  title: string,
  label: string,
  timeoutMs: number,
): Promise<HostedDocument> {
  return await waitForHostedRow(page, title, label, timeoutMs, (status) =>
    singleHostedRow(status.rows),
  );
}

export async function waitForHostedProjectedTitle(
  page: import("playwright").Page,
  title: string,
  label: string,
  timeoutMs: number,
): Promise<HostedDocument> {
  return await waitForHostedRow(
    page,
    title,
    label,
    timeoutMs,
    (status) =>
      singleHostedRow(status.rows) ??
      singleHostedRow(status.devtoolsRows) ??
      status.devtoolsRows.find((item) => item.title === title),
  );
}

export async function waitForHostedProjectedDocument(
  page: import("playwright").Page,
  label: string,
  timeoutMs: number,
): Promise<HostedDocument> {
  return await waitForHostedRow(
    page,
    undefined,
    label,
    timeoutMs,
    (status) => singleHostedRow(status.rows) ?? singleHostedRow(status.devtoolsRows),
  );
}

export async function waitForAllHostedTitle(
  pages: import("playwright").Page[],
  title: string,
  label: string,
  timeoutMs: number,
  labels: readonly string[],
  skipRevList = false,
): Promise<void> {
  await waitForHostedCondition(label, timeoutMs, async () => {
    const statuses = await Promise.all(pages.map((page) => hostedStatus(page, skipRevList)));
    assertHostedStatus(...statuses);
    const rows = statuses.map((status) => singleHostedRow(status.rows));
    return {
      detail: hostedGroupWaitDetail(labels, title, statuses),
      done: rows.every((row) => row?.title === title),
      value: undefined,
    };
  });
}

export async function waitForAllHostedBody(
  pages: import("playwright").Page[],
  body: string,
  label: string,
  timeoutMs: number,
  labels: readonly string[],
): Promise<void> {
  await waitForHostedCondition(label, timeoutMs, async () => {
    const [statuses, bodies] = await Promise.all([
      Promise.all(pages.map((page) => hostedStatus(page, true))),
      Promise.all(
        pages.map((page) =>
          page
            .evaluate(async () => {
              const state = (
                globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
              ).__embeddedHostedState;
              return await state.readBody((await state.one())._id);
            })
            .then((value) => ({ value }))
            .catch((error: unknown) => ({
              error: error instanceof Error ? error.message : String(error),
            })),
        ),
      ),
    ]);
    assertHostedStatus(...statuses);
    return {
      detail: {
        bodies,
        expectedBody: body,
        devices: hostedGroupWaitDetail(labels, label, statuses),
      },
      done: bodies.every((result) => "value" in result && result.value === body),
      value: undefined,
    };
  });
}

export function hostedStatusRevCount(status: HostedDeviceStatus): number {
  const row = singleHostedRow(status.rows);
  if (!row) return 0;
  const revs = status.revs[row._id];
  return Array.isArray(revs) ? revs.length : 0;
}

function hostedGroupWaitDetail(
  labels: readonly string[],
  title: string,
  statuses: HostedDeviceStatus[],
): Record<string, unknown> {
  const detail: Record<string, unknown> = {};
  for (const [index, status] of statuses.entries()) {
    detail[labels[index] ?? `device-${index}`] = hostedWaitDetail(title, status);
  }
  return detail;
}

export function hostedWaitDetail(title: string, status: HostedDeviceStatus): unknown {
  const remoteTicks = status.events
    .filter((event) => event.type === "remote" && event.tick !== undefined)
    .map((event) => event.tick!);
  const remoteEvents = status.events.filter((event) => event.type === "remote");
  const remoteDebugEvents = status.events.filter(
    (event) =>
      event.type === "debug" &&
      (event.phase?.startsWith("worker:remote") || event.phase?.startsWith("worker:wasm:thread")),
  );
  const meaningfulRemoteTicks = remoteTicks.filter((tick) => {
    return (
      (tick.changedTables?.length ?? 0) > 0 ||
      (tick.pushAccepted ?? 0) > 0 ||
      (tick.pushAttempted ?? 0) > 0 ||
      (tick.pushFailed ?? 0) > 0 ||
      (tick.pushed ?? 0) > 0 ||
      (tick.received ?? 0) > 0 ||
      (tick.retainedRevisions ?? 0) > 0 ||
      (tick.rowsApplied ?? 0) > 0 ||
      (tick.sent ?? 0) > 0
    );
  });
  return {
    devtoolsRows: status.devtoolsRows.map((item) => ({ id: item._id, title: item.title })),
    allDevtoolsRows: status.allDevtoolsRows
      .slice(0, 12)
      .map((item) => ({ id: item._id, title: item.title })),
    crdtFields: status.crdtFields,
    dirtyHeads: status.dirtyHeads,
    events: status.events.slice(-24),
    errors: status.errors,
    remoteTickTotals: status.remoteTickTotals,
    remoteDebugEvents: remoteDebugEvents.slice(-80),
    remoteEvents: remoteEvents.slice(-24),
    meaningfulRemoteTicks: meaningfulRemoteTicks.slice(-24),
    remoteTicks: remoteTicks.slice(-24),
    idMappings: status.idMappings,
    projections: status.projections,
    revs: status.revs,
    rows: status.rows.map((item) => ({ id: item._id, title: item.title })),
    storageId: status.storageId,
    title,
  };
}

export function hostedConflictWaitDetail(
  labels: readonly string[],
  statuses: HostedDeviceStatus[],
): Record<string, unknown> {
  const detail: Record<string, unknown> = {};
  for (const [index, status] of statuses.entries()) {
    detail[labels[index] ?? `device-${index}`] = {
      conflictCount: Object.values(status.revs).reduce(
        (sum, revs) =>
          sum + (Array.isArray(revs) ? revs.filter((rev) => rev.status === "conflict").length : 0),
        0,
      ),
      events: status.events.slice(-8),
      rows: status.rows.map((item) => ({ id: item._id, title: item.title })),
      storageId: status.storageId,
    };
  }
  return detail;
}

export async function waitForHostedCondition<T>(
  label: string,
  timeoutMs: number,
  check: () => Promise<{ detail?: unknown; done: boolean; value: T }>,
): Promise<T> {
  const deadline = getTimerTime() + timeoutMs;
  let lastDetail: unknown;
  while (getTimerTime() < deadline) {
    try {
      const result = await check();
      lastDetail = result.detail;
      if (result.done) return result.value;
    } catch (error) {
      lastDetail = error instanceof Error ? error.message : String(error);
    }
    await sleep(250);
  }
  throw new HostedWaitError(label, lastDetail);
}

export function assertHostedStatus(...statuses: Array<HostedDeviceStatus | string[]>): void {
  const errors = statuses.flatMap((status) => (Array.isArray(status) ? status : status.errors));
  if (errors.length > 0) {
    throw new Error(`Hosted browser sync observed errors:\n${errors.join("\n")}`);
  }
}

export function singleHostedRow(rows: HostedDocument[]): HostedDocument | undefined {
  return rows.length === 1 ? rows[0] : undefined;
}

export function hostedConvexId(status: HostedDeviceStatus, localId: string): string {
  const mapping = status.idMappings.find((entry) => entry.localId === localId);
  const convexId = mapping?.convexId;
  if (typeof convexId !== "string" || convexId.length === 0) {
    throw new Error(`Hosted document ${localId} has no settled Convex ID mapping.`);
  }
  return convexId;
}

export function hostedConflictObserved(...statuses: HostedDeviceStatus[]): boolean {
  return statuses.some((status) => {
    if (
      Object.values(status.revs).some((revs) =>
        Array.isArray(revs) ? revs.some((rev) => rev.status === "conflict") : false,
      )
    ) {
      return true;
    }
    return status.events.some((event) => {
      if (event.type === "conflict") return true;
      if ((event.tick?.retainedRevisions ?? 0) > 0) return true;
      return false;
    });
  });
}
