import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { getTimerTime } from "../../../src/lib/time.js";
import { observePageFailures } from "../../testkit/browser/page.js";
import type {
  HostedDeviceState,
  HostedDeviceStatus,
  HostedEventSummary,
} from "../../testkit/browser/hostedPage.js";
import {
  assertHostedRemoteReachable,
  assertHostedStatus,
  closeHostedPages,
  hostedClose,
  hostedConvexId,
  hostedCreate,
  hostedDraftWrite,
  hostedOne,
  hostedRevs,
  hostedSnapshot,
  hostedStatus,
  hostedStatusRevCount,
  hostedWaitDetail,
  hostedWatchDocument,
  installHostedDevices,
  singleHostedRow,
  waitForAllHostedTitle,
  waitForHostedProjectedDocument,
  waitForHostedProjectedTitle,
  waitForHostedPull,
  waitForHostedPushSettlement,
} from "../../testkit/browser/hostedHarness.js";
import type { PlaywrightCommandContext } from "../../testkit/browser/context.js";
import { replaceHostedRevisionVolume, revisionVolumeId } from "./options.js";
import { summarizeBenchSamples } from "./stats.js";
import type {
  BrowserScaleBenchSample,
  HostedReconnectVolumeBenchOptions,
  HostedReconnectVolumeBenchReport,
  HostedScaleBenchOptions,
  HostedScaleBenchReport,
} from "./types.js";

export async function runHostedScaleBenchmark(
  commandContext: PlaywrightCommandContext,
  pageUrl: string,
  browserUrl: string,
  options: HostedScaleBenchOptions,
): Promise<HostedScaleBenchReport> {
  const browser = commandContext.context.browser();
  if (!browser) {
    throw new Error(
      "Hosted scale benchmark requires a Playwright browser with newContext support.",
    );
  }
  const timeoutMs = options.timeoutMs ?? 120_000;
  await assertHostedRemoteReachable(options.remoteUrl, Math.min(timeoutMs, 5_000));
  const runId = `hosted-scale-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
  const contexts = await Promise.all(
    Array.from({ length: options.clients }, () => browser.newContext()),
  );
  const pages = await Promise.all(contexts.map((context) => context.newPage()));
  const labels = pages.map((_, index) => `device-${index}`);
  const installedPages: import("playwright").Page[] = [];
  const failures: string[] = [];
  for (const page of pages) observePageFailures(page, failures);
  try {
    await installHostedDevices(pages, installedPages, labels, pageUrl, browserUrl, {
      queryLimit: 10_000,
      remoteUrl: options.remoteUrl,
      runId,
    });
    const primary = pages[0];
    if (!primary) throw new Error("Hosted scale benchmark needs at least one browser device.");

    const seedTitle = `${runId}: seed`;
    const beforeSeed = await hostedStatus(primary, true);
    const documentId = await hostedCreate(primary, seedTitle);
    await waitForHostedPushSettlement(
      primary,
      beforeSeed.remoteTickTotals,
      "hosted scale seed settlement",
      timeoutMs,
    );
    await waitForAllHostedTitle(
      pages,
      seedTitle,
      "hosted scale seed convergence",
      timeoutMs,
      labels,
      options.skipRevList === true,
    );
    const baselineStatuses = await Promise.all(pages.map((page) => hostedStatus(page, true)));
    const baselineRemoteTicks = summarizeHostedRemoteTicks(baselineStatuses);
    const baselineEventCounts = baselineStatuses.map((status) => status.events.length);

    const revCreateSamples: number[] = [];
    const revCycleSamples: number[] = [];
    const revWriteSamples: number[] = [];
    for (let index = 0; index < options.revs; index += 1) {
      const cycleStartedAt = getTimerTime();
      const title = `${runId}: rev-${index}`;
      const beforeWrite = await hostedStatus(primary, true);
      const writeStartedAt = getTimerTime();
      await hostedDraftWrite(primary, documentId, title);
      await waitForHostedPushSettlement(
        primary,
        beforeWrite.remoteTickTotals,
        `hosted scale rev ${index} draft settlement`,
        timeoutMs,
      );
      revWriteSamples.push(getTimerTime() - writeStartedAt);
      const beforeSnapshot = await hostedStatus(primary, true);
      const startedAt = getTimerTime();
      const rev = await hostedSnapshot(primary, documentId);
      await waitForHostedPushSettlement(
        primary,
        beforeSnapshot.remoteTickTotals,
        `hosted scale rev ${index} savepoint settlement`,
        timeoutMs,
      );
      revCreateSamples.push(getTimerTime() - startedAt);
      revCycleSamples.push(getTimerTime() - cycleStartedAt);
      if (!rev) throw new Error(`rev.create returned null at hosted scale rev ${index}`);
    }
    const revList = options.skipRevList ? null : await hostedRevs(primary, documentId);

    const writeSamples: number[] = [];
    if (!Number.isSafeInteger(options.writes) || options.writes < 1) {
      throw new Error("Hosted scale writes must be a positive integer.");
    }
    let fanoutWrites = 0;
    let finalTitle = options.revs > 0 ? `${runId}: rev-${options.revs - 1}` : seedTitle;
    while (fanoutWrites < options.writes) {
      fanoutWrites += 1;
      finalTitle = `${runId}: fanout-${fanoutWrites}`;
      const startedAt = getTimerTime();
      await hostedDraftWrite(primary, documentId, finalTitle);
      writeSamples.push(getTimerTime() - startedAt);
    }
    const primaryAfterFanout = await hostedStatus(primary, options.skipRevList === true);
    const primaryRowAfterFanout = singleHostedRow(primaryAfterFanout.rows);
    const primaryStorageRowAfterFanout = singleHostedRow(primaryAfterFanout.devtoolsRows);
    if (
      primaryRowAfterFanout?.title !== finalTitle ||
      primaryStorageRowAfterFanout?.title !== finalTitle
    ) {
      throw new Error(
        `Primary did not persist final awaited hosted fanout write. Last state: ${JSON.stringify(
          hostedWaitDetail(finalTitle, primaryAfterFanout),
        )}`,
      );
    }
    const streamConvergenceStartedAt = getTimerTime();
    await waitForAllHostedTitle(
      pages,
      finalTitle,
      "hosted scale final convergence",
      timeoutMs,
      labels,
      options.skipRevList === true,
    );
    const streamConvergenceMs = getTimerTime() - streamConvergenceStartedAt;
    const statuses = await Promise.all(
      pages.map((page) => hostedStatus(page, options.skipRevList === true)),
    );
    assertHostedStatus(...statuses, failures);
    const rows = statuses.map((status) => singleHostedRow(status.rows));
    const observerFinalTitles = rows.map((row) => row?.title ?? null);
    const remotePullMs = summarizeHostedRemotePhase(
      statuses,
      baselineEventCounts,
      (event) => (event.tick?.pullAttempted ?? 0) > 0,
    );
    const remotePushMs = summarizeHostedRemotePhase(
      statuses,
      baselineEventCounts,
      (event) =>
        (event.tick?.pushAttempted ?? 0) > 0 ||
        (event.tick?.pushAccepted ?? 0) > 0 ||
        (event.tick?.pushConflicts ?? 0) > 0 ||
        (event.tick?.pushRebases ?? 0) > 0 ||
        (event.tick?.pushFailed ?? 0) > 0,
    );
    const remoteTicks = subtractHostedRemoteTicks(
      summarizeHostedRemoteTicks(statuses),
      baselineRemoteTicks,
    );
    return {
      browser: "chromium",
      clients: options.clients,
      finalTitle,
      generatedAt: new Date().toISOString(),
      notes: [
        "remote is enabled; every browser device uses an isolated storage id and Playwright context",
        "revision volume is created through normal app mutations and authorized component calls",
        "revision history is not copied through a privileged peer transport",
        "fanout measures the final primary write converging to every benchmark device",
      ],
      observerFinalTitles,
      observerRevCounts: statuses.map((status) =>
        options.skipRevList ? null : hostedStatusRevCount(status),
      ),
      observerStorageIds: statuses.map((status) => status.storageId),
      remoteTicks,
      revs: options.revs,
      results: {
        allObserversSawFinal: observerFinalTitles.every((title) => title === finalTitle),
        fanoutWrites,
        remotePullMs,
        remotePushMs,
        revCount: revList?.length ?? null,
        revCreateMs: summarizeBenchSamples(revCreateSamples),
        revCycleMs: summarizeBenchSamples(revCycleSamples),
        revListSkipped: options.skipRevList === true,
        revWriteMs: summarizeBenchSamples(revWriteSamples),
        streamConvergenceMs: summarizeBenchSamples([streamConvergenceMs]),
        writeMs: summarizeBenchSamples(writeSamples),
      },
      runId,
      writes: options.writes,
    };
  } finally {
    await closeHostedPages(installedPages, pages, contexts);
  }
}

export async function runHostedReconnectVolumeBenchmark(
  commandContext: PlaywrightCommandContext,
  pageUrl: string,
  browserUrl: string,
  options: HostedReconnectVolumeBenchOptions,
): Promise<HostedReconnectVolumeBenchReport> {
  const browser = commandContext.context.browser();
  if (!browser) {
    throw new Error(
      "Hosted reconnect-with-volume benchmark requires a Playwright browser with newContext support.",
    );
  }
  const timeoutMs = Math.min(300_000, options.timeoutMs ?? 120_000);
  await assertHostedRemoteReachable(options.remoteUrl, Math.min(timeoutMs, 5_000));
  const runId = `hosted-reconnect-volume-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
  const clientCount = Math.max(2, options.clients);
  const labels = Array.from({ length: clientCount }, (_, index) =>
    index === 0 ? "writer" : index === 1 ? "observer" : `peer-${index}`,
  );
  const contexts = await Promise.all(labels.map(() => browser.newContext()));
  const pages = await Promise.all(contexts.map((context) => context.newPage()));
  const writer = pages[0];
  const observer = pages[1];
  if (!writer || !observer) throw new Error("Hosted reconnect benchmark needs two pages.");
  const installedPages: import("playwright").Page[] = [];
  const failures: string[] = [];
  for (const page of pages) observePageFailures(page, failures);
  try {
    await installHostedDevices(pages, installedPages, labels, pageUrl, browserUrl, {
      queryLimit: Math.max(10_000, options.revs + 128),
      remoteUrl: options.remoteUrl,
      runId,
    });

    const seedTitle = `${runId}: seed`;
    const documentId = await hostedCreate(writer, seedTitle);
    await waitForAllHostedTitle(pages, seedTitle, "reconnect seed convergence", timeoutMs, labels);
    const seededDocuments = await Promise.all(pages.map((page) => hostedOne(page)));
    const beforePointScopes = await Promise.all(pages.map((page) => hostedStatus(page, true)));
    await Promise.all(
      pages.map((page, index) => hostedWatchDocument(page, seededDocuments[index]!._id)),
    );
    await Promise.all(
      pages.map((page, index) =>
        waitForHostedPull(
          page,
          beforePointScopes[index]!.remoteTickTotals.pullAttempted,
          `reconnect point scope ${labels[index]}`,
          timeoutMs,
        ),
      ),
    );
    const reconnectBaselines = await Promise.all(pages.map((page) => hostedStatus(page, true)));
    const seededWriterStatus = reconnectBaselines[0]!;
    const baselineRemoteTicks = summarizeHostedRemoteTicks(reconnectBaselines);
    const baselineEventCounts = reconnectBaselines.map((status) => status.events.length);
    const convexDocumentId = hostedConvexId(seededWriterStatus, documentId);

    await hostedClose(observer);

    const seedStartedAt = getTimerTime();
    replaceHostedRevisionVolume({
      deployment: options.deployment,
      remoteUrl: options.remoteUrl,
      revs: options.revs,
      rowId: convexDocumentId,
    });
    const seedMs = getTimerTime() - seedStartedAt;
    const hostedClient = new ConvexHttpClient(options.remoteUrl);
    const hostedRevision = makeFunctionReference<"query">("rev:get");
    const hostedRevisionArgs = {
      id: convexDocumentId,
      revId: revisionVolumeId(Math.max(0, options.revs - 1)),
    };
    const hostedRevFirstReadStartedAt = getTimerTime();
    const hostedSeed = await hostedClient.query(hostedRevision, hostedRevisionArgs);
    const hostedRevFirstReadMs = getTimerTime() - hostedRevFirstReadStartedAt;
    const hostedRevReadSamples: number[] = [];
    for (let sample = 0; sample < 5; sample += 1) {
      const startedAt = getTimerTime();
      await hostedClient.query(hostedRevision, hostedRevisionArgs);
      hostedRevReadSamples.push(getTimerTime() - startedAt);
    }
    if (options.revs > 0 && hostedSeed === null) {
      throw new Error(
        "Imported hosted revision was not readable through the authorized app query.",
      );
    }

    const volumeFinalTitle = `${runId}: volume`;
    const beforeOfflineWrite = await hostedStatus(writer, true);
    const offlineWriteStartedAt = getTimerTime();
    await hostedDraftWrite(writer, documentId, volumeFinalTitle);
    const offlineWriteMs = getTimerTime() - offlineWriteStartedAt;
    const offlineRevStartedAt = getTimerTime();
    const offlineRev = await hostedSnapshot(writer, documentId);
    const offlineRevCreateMs = getTimerTime() - offlineRevStartedAt;
    if (!offlineRev) throw new Error("rev.create returned null after hosted volume seed");
    await waitForHostedPushSettlement(
      writer,
      beforeOfflineWrite.remoteTickTotals,
      "reconnect offline write settlement",
      timeoutMs,
    );
    await waitForHostedProjectedTitle(
      writer,
      volumeFinalTitle,
      "writer volume final title",
      timeoutMs,
    );
    const reconnectStartedAt = getTimerTime();
    const openTiming = await hostedOpenTimed(observer, true);
    await waitForAllHostedTitle(
      pages,
      volumeFinalTitle,
      "reconnect volume catchup",
      timeoutMs,
      labels,
      options.skipRevList === true,
    );
    const reconnectStartToConvergenceMs = getTimerTime() - reconnectStartedAt;
    const observerBeforeForeground = await hostedStatus(observer, options.skipRevList === true);
    const observerForegroundDocument =
      singleHostedRow(observerBeforeForeground.rows) ??
      singleHostedRow(observerBeforeForeground.devtoolsRows) ??
      (await waitForHostedProjectedDocument(
        observer,
        "observer foreground base document",
        timeoutMs,
      ));
    const streamConvergenceStartedAt = getTimerTime();

    const foregroundTitle = `${runId}: foreground`;
    const foregroundWriteStartedAt = getTimerTime();
    await hostedDraftWrite(observer, observerForegroundDocument._id, foregroundTitle);
    const foregroundDocWriteMs = getTimerTime() - foregroundWriteStartedAt;
    const foregroundRevStartedAt = getTimerTime();
    const foregroundRev = await hostedSnapshot(observer, observerForegroundDocument._id);
    const foregroundRevCreateMs = getTimerTime() - foregroundRevStartedAt;
    if (!foregroundRev) throw new Error("foreground rev.create returned null after catchup");

    await waitForAllHostedTitle(
      pages,
      foregroundTitle,
      "reconnect final convergence",
      timeoutMs,
      labels,
      options.skipRevList === true,
    );
    const streamConvergenceMs = getTimerTime() - streamConvergenceStartedAt;
    const statuses = await Promise.all(
      pages.map((page) => hostedStatus(page, options.skipRevList === true)),
    );
    assertHostedStatus(...statuses, failures);
    const writerStatus = statuses[0]!;
    const observerStatus = statuses[1]!;
    const writerFinalTitle = singleHostedRow(writerStatus.rows)?.title ?? null;
    const observerFinalTitle = singleHostedRow(observerStatus.rows)?.title ?? null;
    const clientFinalTitles = statuses.map((status) => singleHostedRow(status.rows)?.title ?? null);
    const finalConvergenceCorrect = clientFinalTitles.every((title) => title === foregroundTitle);
    const firstRemoteEventAfterOpenMs = await hostedFirstRemoteEventAfterOpen(observer);
    const remoteTicks = {
      observer: subtractHostedRemoteTicks(
        observerStatus.remoteTickTotals,
        reconnectBaselines[1]!.remoteTickTotals,
      ),
      total: subtractHostedRemoteTicks(summarizeHostedRemoteTicks(statuses), baselineRemoteTicks),
      writer: subtractHostedRemoteTicks(
        writerStatus.remoteTickTotals,
        reconnectBaselines[0]!.remoteTickTotals,
      ),
    };
    return {
      browser: "chromium",
      clientFinalTitles,
      clientStorageIds: statuses.map((status) => status.storageId),
      clients: clientCount,
      foregroundTitle,
      generatedAt: new Date().toISOString(),
      notes: [
        "first slice uses isolated browser contexts: one live writer, one restarted observer, and any requested live peers",
        "observer is fully closed while retained revision history is imported into the component and one ordinary app write is settled",
        "the component import replaces revision rows and is restricted to an explicitly named non-production deployment",
        "hosted revision volume is verified through the app-authorized rev:get query; localRevCount reports only revision metadata currently mirrored into the device store",
        "clients is benchmark-controlled; clients below 2 are raised to the minimum writer plus observer shape",
        "firstLocalQueryMs measures reconnect start to the observer's first local seeded document query result",
        "reconnectStartToFirstRemoteEventMs measures reconnect start to the observer's first remote event after reopen",
        "reconnectStartToConvergenceMs ends when the restarted observer catches up to the offline authoritative write",
        "streamConvergenceMs measures an app write plus savepoint issued by the observer after catchup and converging back to every client",
        "foreground latency samples run on the reconnecting observer, not the live writer",
      ],
      observerFinalTitle,
      observerStorageId: observerStatus.storageId,
      remoteTicks,
      revs: options.revs,
      runId,
      seedTitle,
      volumeFinalTitle,
      writerFinalTitle,
      writerStorageId: writerStatus.storageId,
      results: {
        finalConvergenceCorrect,
        firstLocalQueryMs: summarizeBenchSamples([openTiming.firstLocalQueryMs]),
        foregroundDocWriteMs: summarizeBenchSamples([foregroundDocWriteMs]),
        foregroundRevCreateMs: summarizeBenchSamples([foregroundRevCreateMs]),
        localRowCountAtFirstQuery: openTiming.localRowCount,
        localTitleAtFirstQuery: openTiming.localTitle,
        offlineRevCreateMs: summarizeBenchSamples([offlineRevCreateMs]),
        offlineWriteMs: summarizeBenchSamples([offlineWriteMs]),
        reconnectStartToFirstRemoteEventMs: summarizeBenchSamples(
          firstRemoteEventAfterOpenMs === null ? [] : [firstRemoteEventAfterOpenMs],
        ),
        reconnectStartToConvergenceMs: summarizeBenchSamples([reconnectStartToConvergenceMs]),
        remotePullMs: summarizeHostedRemotePhase(
          [observerStatus],
          [baselineEventCounts[1]!],
          (event) => (event.tick?.pullAttempted ?? 0) > 0,
        ),
        hostedRevFirstReadMs: summarizeBenchSamples([hostedRevFirstReadMs]),
        hostedRevReadMs: summarizeBenchSamples(hostedRevReadSamples),
        hostedSeedVisible: options.revs === 0 || hostedSeed !== null,
        localRevCount: options.skipRevList === true ? null : hostedStatusRevCount(observerStatus),
        revListSkipped: options.skipRevList === true,
        streamConvergenceMs: summarizeBenchSamples([streamConvergenceMs]),
        storeJobs: remoteTicks.observer.storeJobs,
        seedMs: summarizeBenchSamples([seedMs]),
      },
    };
  } finally {
    await closeHostedPages(installedPages, pages, contexts);
  }
}

interface HostedOpenTiming {
  firstLocalQueryMs: number;
  localRowCount: number;
  localTitle: string | null;
}

interface HostedOpenMeasurement {
  firstRemoteEventAfterOpenMs: number | null;
}

async function hostedOpenTimed(
  page: import("playwright").Page,
  remoteEnabled: boolean,
): Promise<HostedOpenTiming> {
  return await page.evaluate(async (remoteEnabled) => {
    const state = (
      globalThis as typeof globalThis & {
        __embeddedHostedState: HostedDeviceState;
      }
    ).__embeddedHostedState;
    await state.close();
    const startedAt = performance.now();
    const measurement: HostedOpenMeasurement = { firstRemoteEventAfterOpenMs: null };
    const push = state.events.push.bind(state.events);
    state.events.push = (...events) => {
      if (
        measurement.firstRemoteEventAfterOpenMs === null &&
        events.some((event) => event.type === "remote")
      ) {
        measurement.firstRemoteEventAfterOpenMs = performance.now() - startedAt;
        state.events.push = push;
      }
      return push(...events);
    };
    (
      globalThis as typeof globalThis & {
        __embeddedHostedOpenMeasurement?: HostedOpenMeasurement;
      }
    ).__embeddedHostedOpenMeasurement = measurement;
    try {
      await state.open(remoteEnabled);
      const initialRows = await state.rows();
      return {
        firstLocalQueryMs: performance.now() - startedAt,
        localRowCount: initialRows.length,
        localTitle:
          initialRows.length === 1 ? initialRows[0]!.title : (initialRows.at(-1)?.title ?? null),
      };
    } catch (error) {
      state.events.push = push;
      throw error;
    }
  }, remoteEnabled);
}

async function hostedFirstRemoteEventAfterOpen(
  page: import("playwright").Page,
): Promise<number | null> {
  return await page.evaluate(() => {
    return (
      (
        globalThis as typeof globalThis & {
          __embeddedHostedOpenMeasurement?: HostedOpenMeasurement;
        }
      ).__embeddedHostedOpenMeasurement?.firstRemoteEventAfterOpenMs ?? null
    );
  });
}

function summarizeHostedRemoteTicks(
  statuses: HostedDeviceStatus[],
): HostedScaleBenchReport["remoteTicks"] {
  const totals: HostedScaleBenchReport["remoteTicks"] = {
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
  for (const status of statuses) {
    totals.pullAttempted += status.remoteTickTotals.pullAttempted;
    totals.pushAccepted += status.remoteTickTotals.pushAccepted;
    totals.pushAttempted += status.remoteTickTotals.pushAttempted;
    totals.pushConflicts += status.remoteTickTotals.pushConflicts;
    totals.pushRebases += status.remoteTickTotals.pushRebases;
    totals.pushFailed += status.remoteTickTotals.pushFailed;
    totals.received += status.remoteTickTotals.received;
    totals.retainedRevisions += status.remoteTickTotals.retainedRevisions;
    totals.rowsApplied += status.remoteTickTotals.rowsApplied;
    totals.sent += status.remoteTickTotals.sent;
    totals.storeJobs += status.remoteTickTotals.storeJobs;
  }
  return totals;
}

function subtractHostedRemoteTicks(
  total: HostedScaleBenchReport["remoteTicks"],
  baseline: HostedScaleBenchReport["remoteTicks"],
): HostedScaleBenchReport["remoteTicks"] {
  return {
    pullAttempted: Math.max(0, total.pullAttempted - baseline.pullAttempted),
    pushAccepted: Math.max(0, total.pushAccepted - baseline.pushAccepted),
    pushAttempted: Math.max(0, total.pushAttempted - baseline.pushAttempted),
    pushConflicts: Math.max(0, total.pushConflicts - baseline.pushConflicts),
    pushRebases: Math.max(0, total.pushRebases - baseline.pushRebases),
    pushFailed: Math.max(0, total.pushFailed - baseline.pushFailed),
    received: Math.max(0, total.received - baseline.received),
    retainedRevisions: Math.max(0, total.retainedRevisions - baseline.retainedRevisions),
    rowsApplied: Math.max(0, total.rowsApplied - baseline.rowsApplied),
    sent: Math.max(0, total.sent - baseline.sent),
    storeJobs: Math.max(0, total.storeJobs - baseline.storeJobs),
  };
}

function summarizeHostedRemotePhase(
  statuses: HostedDeviceStatus[],
  baselineEventCounts: number[],
  includes: (event: HostedEventSummary) => boolean,
): BrowserScaleBenchSample {
  const values = statuses.flatMap((status, index) =>
    status.events
      .slice(baselineEventCounts[index] ?? 0)
      .filter(
        (event) =>
          event.type === "remote" &&
          (event.status === "tick" || event.status === "idle" || event.status === "error") &&
          event.durationMs !== undefined &&
          includes(event),
      )
      .map((event) => event.durationMs!),
  );
  return summarizeBenchSamples(values);
}
