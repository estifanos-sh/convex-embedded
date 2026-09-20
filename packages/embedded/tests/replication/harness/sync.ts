import { getTimerTime } from "../../../src/lib/time.js";
import { observePageFailures } from "../../testkit/browser/page.js";
import { installHostedDevicePage } from "../../testkit/browser/hostedPage.js";
import type { HostedRevEntry } from "../../testkit/browser/hostedPage.js";
import type {
  HostedDocumentsSyncOptions,
  HostedDocumentsSyncResult,
} from "../../testkit/browser/hostedSync.js";
import {
  assertHostedRemoteReachable,
  assertHostedStatus,
  closeHostedPages,
  hostedBodyWrite,
  hostedClose,
  hostedConflictObserved,
  hostedConflictWaitDetail,
  hostedConvexId,
  hostedCreate,
  hostedDraftWrite,
  hostedGetSnapshot,
  hostedOne,
  hostedOpen,
  hostedReopenBody,
  hostedRestoreSnapshot,
  hostedSnapshot,
  hostedStatus,
  singleHostedRow,
  waitForAllHostedBody,
  waitForAllHostedTitle,
  waitForHostedCondition,
  waitForHostedPushSettlement,
  waitForHostedTitle,
} from "../../testkit/browser/hostedHarness.js";
import type { PlaywrightCommandContext } from "../../testkit/browser/context.js";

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
    if (bodyIndex < bodyMarker.length) throw new Error("Hosted merge body marker was not found.");
    await hostedBodyWrite(pageA, (await hostedOne(pageA))._id, {
      index: bodyIndex,
      delete: 0,
      insert: " A",
    });
    const bodyA = `${bodyBase.slice(0, bodyIndex)} A${bodyBase.slice(bodyIndex)}`;
    await waitForAllHostedBody(
      allPages,
      bodyA,
      "device A merge body propagation",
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
      "device B merge body propagation",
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
    // The restored history is the new epoch's base for every device, the restorer included: an
    // edit from a device that did not restore stands on it and reaches the rest.
    const bodyAfterRestore = `${bodyB} after restore`;
    await hostedBodyWrite(pageB, (await hostedOne(pageB))._id, {
      index: bodyB.length,
      delete: 0,
      insert: " after restore",
    });
    await waitForAllHostedBody(
      allPages,
      bodyAfterRestore,
      "post-restore body edit",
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
    !entry.rev.merge.some((field) => field.field === "body" && field.kind === "doc")
  ) {
    throw new Error(`Snapshot revision has the wrong semantics: ${JSON.stringify(entry.rev)}`);
  }
}
