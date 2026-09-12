import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { getTimerTime } from "../../../src/lib/time.js";
import { installHostedDevicePage, observePageFailures } from "../../browser/harness/page.js";
import { setTimeout as sleep } from "node:timers/promises";
import { replaceHostedRevisionVolume, revisionVolumeId } from "./options.js";
import { HostedWaitError } from "./types.js";
import type {
  BrowserScaleBenchSample,
  HostedDeviceState,
  HostedDeviceStatus,
  HostedDocument,
  HostedDocumentsSyncOptions,
  HostedDocumentsSyncResult,
  HostedEventSummary,
  HostedOpenTiming,
  HostedReconnectVolumeBenchOptions,
  HostedReconnectVolumeBenchReport,
  HostedRemoteTickTotals,
  HostedRevEntry,
  HostedScaleBenchOptions,
  HostedScaleBenchReport,
  PlaywrightCommandContext,
} from "./types.js";

async function assertHostedRemoteReachable(remoteUrl: string, timeoutMs: number): Promise<void> {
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

async function installBenchmarkDevices(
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

async function closeHostedPages(
  installedPages: import("playwright").Page[],
  pages: import("playwright").Page[],
  contexts: import("playwright").BrowserContext[],
): Promise<void> {
  await Promise.all(installedPages.map((page) => hostedClose(page))).catch(() => undefined);
  await Promise.all(pages.map((page) => page.close())).catch(() => undefined);
  await Promise.all(contexts.map((context) => context.close())).catch(() => undefined);
}

export async function runHostedDocumentsSync(
  commandContext: PlaywrightCommandContext,
  pageUrl: string,
  browserUrl: string,
  options: HostedDocumentsSyncOptions,
): Promise<HostedDocumentsSyncResult> {
  const browser = commandContext.context.browser();
  if (!browser) {
    throw new Error("Hosted browser sync requires a Playwright browser with newContext support.");
  }
  const timeoutMs = options.timeoutMs ?? 45_000;
  await assertHostedRemoteReachable(options.remoteUrl, Math.min(timeoutMs, 5_000));
  const runId = `hosted-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
  const deviceNames = ["a", "b", "c", "d", "e"] as const;
  const contexts = await Promise.all(deviceNames.map(() => browser.newContext()));
  const pages = await Promise.all(contexts.map((context) => context.newPage()));
  const [pageA, pageB, pageC, pageD, pageE] = pages;
  if (
    pageA === undefined ||
    pageB === undefined ||
    pageC === undefined ||
    pageD === undefined ||
    pageE === undefined
  ) {
    throw new Error("Hosted browser sync failed to allocate all browser devices.");
  }
  const initialPages = [pageA, pageB, pageC, pageD];
  const installedPages: import("playwright").Page[] = [];
  const failures: string[] = [];
  for (const page of pages) observePageFailures(page, failures);
  const installDevice = async (page: import("playwright").Page, device: string) => {
    await installHostedDevicePage(page, pageUrl, browserUrl, {
      device,
      queryLimit: 10_000,
      remoteUrl: options.remoteUrl,
      runId,
      storageId: `${runId}-device-${device}`,
    });
    installedPages.push(page);
  };

  try {
    await Promise.all(initialPages.map((page, index) => installDevice(page, deviceNames[index]!)));

    const createdTitle = `${runId}: created`;
    const updatedTitle = `${runId}: updated by device b`;
    const offlineATitle = `${runId}: offline edit from a`;
    const offlineBTitle = `${runId}: offline edit from b`;
    const snapshotTitle = `${runId}: snapshot base`;
    const afterSnapshotTitle = `${runId}: after snapshot`;

    const createdId = await hostedCreate(pageA, createdTitle);
    await waitForHostedTitle(pageA, createdTitle, "device A local create", timeoutMs);
    await waitForAllHostedTitle(
      initialPages,
      createdTitle,
      "initial live devices import create",
      timeoutMs,
      deviceNames,
    );
    const createIdStable = (await hostedOne(pageA))._id === createdId;

    const bodyBase = `${createdTitle} body`;
    const beforeBodyWrite = await hostedStatus(pageA, true);
    await hostedBodyWrite(pageA, createdId, { index: 0, delete: 0, insert: bodyBase });
    await waitForHostedPushSettlement(
      pageA,
      beforeBodyWrite.remoteTickTotals,
      "initial document body settlement",
      timeoutMs,
    );
    await waitForAllHostedBody(
      initialPages,
      bodyBase,
      "initial document body propagation",
      timeoutMs,
      deviceNames,
    );

    await hostedDraftWrite(pageB, (await hostedOne(pageB))._id, updatedTitle);
    await waitForHostedTitle(pageB, updatedTitle, "device B local draft write", timeoutMs);
    await waitForAllHostedTitle(
      initialPages,
      updatedTitle,
      "initial live devices import B draft write",
      timeoutMs,
      deviceNames,
    );
    await installDevice(pageE, "e");
    const allPages = [...initialPages, pageE];
    await waitForAllHostedTitle(
      allPages,
      updatedTitle,
      "late device imports B draft write",
      timeoutMs,
      deviceNames,
    );

    const bodyMarker = `${createdTitle} body`;
    const bodyIndex = bodyBase.indexOf(bodyMarker) + bodyMarker.length;
    if (bodyIndex < bodyMarker.length) throw new Error("Hosted CRDT body marker was not found.");
    await hostedBodyWrite(pageA, (await hostedOne(pageA))._id, {
      index: bodyIndex,
      delete: 0,
      insert: " A",
    });
    const bodyA = `${bodyBase.slice(0, bodyIndex)} A${bodyBase.slice(bodyIndex)}`;
    await waitForAllHostedBody(
      allPages,
      bodyA,
      "device A CRDT body propagation",
      timeoutMs,
      deviceNames,
    );
    await hostedBodyWrite(pageB, (await hostedOne(pageB))._id, {
      index: bodyIndex + 2,
      delete: 0,
      insert: " B",
    });
    const bodyB = `${bodyA.slice(0, bodyIndex + 2)} B${bodyA.slice(bodyIndex + 2)}`;
    await waitForAllHostedBody(
      allPages,
      bodyB,
      "device B CRDT body propagation",
      timeoutMs,
      deviceNames,
    );

    await Promise.all([hostedClose(pageA), hostedClose(pageB)]);
    await Promise.all([hostedOpen(pageA, false), hostedOpen(pageB, false)]);
    await hostedDraftWrite(pageA, (await hostedOne(pageA))._id, offlineATitle);
    await hostedDraftWrite(pageB, (await hostedOne(pageB))._id, offlineBTitle);
    await waitForHostedTitle(pageA, offlineATitle, "device A offline local draft write", timeoutMs);
    await waitForHostedTitle(pageB, offlineBTitle, "device B offline local draft write", timeoutMs);
    await Promise.all([hostedClose(pageA), hostedClose(pageB)]);
    await Promise.all([hostedOpen(pageA, false), hostedOpen(pageB, false)]);
    await waitForHostedTitle(
      pageA,
      offlineATitle,
      "device A offline reopen keeps local draft",
      timeoutMs,
    );
    await waitForHostedTitle(
      pageB,
      offlineBTitle,
      "device B offline reopen keeps local draft",
      timeoutMs,
    );
    await Promise.all([hostedClose(pageA), hostedClose(pageB)]);
    await Promise.all([hostedOpen(pageA, true), hostedOpen(pageB, true)]);

    const conflictResult = await waitForHostedCondition(
      "offline edits converge with conflict signal",
      timeoutMs,
      async () => {
        const statuses = await Promise.all(allPages.map((page) => hostedStatus(page)));
        assertHostedStatus(...statuses, failures);
        const titles = [offlineATitle, offlineBTitle];
        const rows = statuses.map((status) => singleHostedRow(status.rows));
        const finalTitle = rows[0]?.title ?? "";
        const sameTitle =
          titles.includes(finalTitle) && rows.every((row) => row?.title === finalTitle);
        const conflictObserved = hostedConflictObserved(...statuses);
        return {
          detail: {
            devices: hostedConflictWaitDetail(deviceNames, statuses),
            conflictObserved,
            finalTitle,
            sameTitle,
          },
          done: Boolean(sameTitle && conflictObserved),
          value: { finalTitle, conflictObserved },
        };
      },
    );

    await hostedDraftWrite(pageA, (await hostedOne(pageA))._id, snapshotTitle);
    await waitForAllHostedTitle(
      allPages,
      snapshotTitle,
      "snapshot base propagation",
      timeoutMs,
      deviceNames,
    );
    const snapshot = await hostedSnapshot(pageA, (await hostedOne(pageA))._id);
    if (!snapshot) throw new Error("Snapshot create did not return a revision.");
    assertSnapshotRevision(
      snapshot,
      hostedConvexId(await hostedStatus(pageA), (await hostedOne(pageA))._id),
      "retained",
    );
    const snapshotSettlement = await waitForHostedCondition(
      "snapshot savepoint becomes readable from device B",
      Math.min(timeoutMs, 10_000),
      async () => {
        const id = (await hostedOne(pageB))._id;
        const revision = await hostedGetSnapshot(pageB, id, snapshot.rev.revId);
        return {
          detail: { revision, snapshot },
          done: revision?.rev.revId === snapshot.rev.revId,
          value: revision,
        };
      },
    );
    if (!snapshotSettlement) throw new Error("Snapshot savepoint was not readable from device B.");
    assertSnapshotRevision(
      snapshotSettlement,
      hostedConvexId(await hostedStatus(pageB), (await hostedOne(pageB))._id),
      "retained",
    );

    await hostedDraftWrite(pageA, (await hostedOne(pageA))._id, afterSnapshotTitle);
    await waitForAllHostedTitle(
      allPages,
      afterSnapshotTitle,
      "post-snapshot edit",
      timeoutMs,
      deviceNames,
    );
    const bodyAfterSnapshot = `${bodyB} after snapshot`;
    await hostedBodyWrite(pageA, (await hostedOne(pageA))._id, {
      index: bodyB.length,
      delete: 0,
      insert: " after snapshot",
    });
    await waitForAllHostedBody(
      allPages,
      bodyAfterSnapshot,
      "post-snapshot body edit",
      timeoutMs,
      deviceNames,
    );
    const preview = await hostedGetSnapshot(
      pageA,
      (await hostedOne(pageA))._id,
      snapshot.rev.revId,
    );
    if (!preview || preview.rev.revId !== snapshot.rev.revId) {
      throw new Error("Snapshot lookup did not return the saved revision.");
    }
    assertSnapshotRevision(
      preview,
      hostedConvexId(await hostedStatus(pageA), (await hostedOne(pageA))._id),
      "retained",
    );

    const restored = await hostedRestoreSnapshot(
      pageA,
      (await hostedOne(pageA))._id,
      snapshot.rev.revId,
    );
    if (!restored || restored.rev.revId !== snapshot.rev.revId) {
      throw new Error("Snapshot restore did not return the saved revision.");
    }
    assertSnapshotRevision(
      restored,
      hostedConvexId(await hostedStatus(pageA), (await hostedOne(pageA))._id),
      "active",
    );
    await waitForAllHostedTitle(
      allPages,
      snapshotTitle,
      "snapshot restore propagation",
      timeoutMs,
      deviceNames,
    );
    await Promise.all(allPages.map((page) => hostedReopenBody(page)));
    await waitForAllHostedBody(
      allPages,
      bodyB,
      "snapshot body restore propagation",
      timeoutMs,
      deviceNames,
    );
    assertHostedStatus(
      ...(await Promise.all(allPages.map((page) => hostedStatus(page)))),
      failures,
    );

    return {
      conflictObserved: conflictResult.conflictObserved,
      createIdStable,
      deviceCount: allPages.length,
      finalTitle: conflictResult.finalTitle,
      restoredTitle: snapshotTitle,
      runId,
      snapshotTitle,
    };
  } finally {
    await closeHostedPages(installedPages, pages, contexts);
  }
}

function assertSnapshotRevision(
  entry: HostedRevEntry,
  id: string,
  status: "active" | "retained",
): void {
  if (
    entry.rev.revId.length === 0 ||
    entry.rev.groupId.length === 0 ||
    !Number.isFinite(entry.rev.updatedTime) ||
    entry.rev.origin !== "savepoint" ||
    entry.rev.status !== status ||
    entry.rev.deleted ||
    entry.rev.table !== "documents" ||
    entry.rev.rowId !== id ||
    !entry.rev.crdt.some((field) => field.field === "body" && field.kind === "doc")
  ) {
    throw new Error(`Snapshot revision has the wrong semantics: ${JSON.stringify(entry.rev)}`);
  }
}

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
    await installBenchmarkDevices(pages, installedPages, labels, pageUrl, browserUrl, {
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
    await installBenchmarkDevices(pages, installedPages, labels, pageUrl, browserUrl, {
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
          observerStatus.firstRemoteEventAfterLastOpenMs === null
            ? []
            : [observerStatus.firstRemoteEventAfterLastOpenMs],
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

async function hostedOpen(page: import("playwright").Page, remoteEnabled: boolean): Promise<void> {
  await page.evaluate(async (remoteEnabled) => {
    const state = (
      globalThis as typeof globalThis & {
        __embeddedHostedState: HostedDeviceState;
      }
    ).__embeddedHostedState;
    await state.open(remoteEnabled);
  }, remoteEnabled);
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
    return await state.openTimed(remoteEnabled);
  }, remoteEnabled);
}

async function hostedWatchDocument(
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

async function hostedClose(page: import("playwright").Page): Promise<void> {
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

async function hostedCreate(page: import("playwright").Page, title: string): Promise<string> {
  return await page.evaluate(async (title) => {
    const state = (
      globalThis as typeof globalThis & {
        __embeddedHostedState: HostedDeviceState;
      }
    ).__embeddedHostedState;
    return await state.create(title);
  }, title);
}

async function hostedDraftWrite(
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

async function hostedBodyWrite(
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

async function hostedReopenBody(page: import("playwright").Page): Promise<void> {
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

async function hostedSnapshot(
  page: import("playwright").Page,
  id: string,
): Promise<HostedRevEntry | null> {
  return await hostedRevision(page, "snapshot", id);
}

async function hostedGetSnapshot(
  page: import("playwright").Page,
  id: string,
  revId: string,
): Promise<HostedRevEntry | null> {
  return await hostedRevision(page, "get", id, revId);
}

async function hostedRestoreSnapshot(
  page: import("playwright").Page,
  id: string,
  revId: string,
): Promise<HostedRevEntry | null> {
  return await hostedRevision(page, "restore", id, revId);
}

async function hostedOne(page: import("playwright").Page): Promise<HostedDocument> {
  return await page.evaluate(async () => {
    const state = (
      globalThis as typeof globalThis & {
        __embeddedHostedState: HostedDeviceState;
      }
    ).__embeddedHostedState;
    return await state.one();
  });
}

async function hostedStatus(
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

async function waitForHostedPushSettlement(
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

async function waitForHostedPull(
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

async function hostedRevs(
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

export function summarizeBenchSamples(values: number[]): BrowserScaleBenchSample {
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

async function waitForHostedTitle(
  page: import("playwright").Page,
  title: string,
  label: string,
  timeoutMs: number,
): Promise<HostedDocument> {
  return await waitForHostedRow(page, title, label, timeoutMs, (status) =>
    singleHostedRow(status.rows),
  );
}

async function waitForHostedProjectedTitle(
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

async function waitForHostedProjectedDocument(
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

async function waitForAllHostedTitle(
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

async function waitForAllHostedBody(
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

function hostedStatusRevCount(status: HostedDeviceStatus): number {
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

function hostedWaitDetail(title: string, status: HostedDeviceStatus): unknown {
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

function hostedConflictWaitDetail(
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

async function waitForHostedCondition<T>(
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

function assertHostedStatus(...statuses: Array<HostedDeviceStatus | string[]>): void {
  const errors = statuses.flatMap((status) => (Array.isArray(status) ? status : status.errors));
  if (errors.length > 0) {
    throw new Error(`Hosted browser sync observed errors:\n${errors.join("\n")}`);
  }
}

function singleHostedRow(rows: HostedDocument[]): HostedDocument | undefined {
  return rows.length === 1 ? rows[0] : undefined;
}

function hostedConvexId(status: HostedDeviceStatus, localId: string): string {
  const mapping = status.idMappings.find((entry) => entry.localId === localId);
  const convexId = mapping?.convexId;
  if (typeof convexId !== "string" || convexId.length === 0) {
    throw new Error(`Hosted document ${localId} has no settled Convex ID mapping.`);
  }
  return convexId;
}

function hostedConflictObserved(...statuses: HostedDeviceStatus[]): boolean {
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
