import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { getTimerTime } from "../../../src/lib/time.js";
import { browserDistPath } from "../../config/paths.js";
import {
  openDurableContext,
  poll,
  REMOTE_STATE_DEADLINE_MS,
  waitForRemoteInvalidation,
  waitForRemoteStatus,
} from "../../testkit/browser/context.js";
import type { PlaywrightCommandContext } from "../../testkit/browser/context.js";
import { listRootDocuments } from "../../testkit/browser/functions.js";
import { installHostedDevicePage } from "../../testkit/browser/hostedPage.js";
import type { HostedDeviceState } from "../../testkit/browser/hostedPage.js";
import {
  assertNoPageFailures,
  disposeBrowserPages,
  installEmbeddedPage,
  observePageFailures,
  sendPageMessage,
  waitForPageBodies,
} from "../../testkit/browser/page.js";
import type { EmbeddedPageState } from "../../testkit/browser/page.js";

export const browserCommands = {
  embeddedOfflineConflictReconnect: async (
    commandContext: unknown,
    remoteUrl: string,
    runId: string,
  ) => {
    const command = commandContext as PlaywrightCommandContext;
    const pageUrl = new URL("/__convex_embedded_page", command.page.url()).toString();
    const { context, ownsContext } = await openDurableContext(command, pageUrl);
    const page = await context.newPage();
    const failures: string[] = [];
    observePageFailures(page, failures);
    let observerPage: import("playwright").Page | undefined;
    const browserUrl = `/@fs${browserDistPath}?offline=${getTimerTime()}`;
    const hosted = new ConvexHttpClient(remoteUrl);
    const history = makeFunctionReference<"query">("rev:list");
    const remove = makeFunctionReference<"mutation">("documents:del");
    const initialTitle = `${runId}:local`;
    const offlineTitle = `${runId}:offline`;
    const authoritativeTitle = `${runId}:authoritative`;
    let remoteId: string | undefined;
    try {
      await installHostedDevicePage(page, pageUrl, browserUrl, {
        device: "offline-protocol",
        queryLimit: 100,
        remoteUrl,
        runId,
        storageId: `offline-protocol-${runId}`,
      });

      const eventStart = await page.evaluate(
        () =>
          (globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState })
            .__embeddedHostedState.events.length,
      );
      const offlineHintStartedAt = getTimerTime();
      await writePageNetwork(page, false);
      await waitForRemoteInvalidation(page, eventStart);
      const offlineHintMs = getTimerTime() - offlineHintStartedAt;
      const localId = await page.evaluate(
        async (title) =>
          await (
            globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
          ).__embeddedHostedState.create(title),
        initialTitle,
      );
      const offlineStatuses = await readRemoteStatuses(page, eventStart);
      if (!offlineStatuses.includes("offline")) {
        throw new Error(
          `Network loss never invalidated remote readiness: ${JSON.stringify(offlineStatuses)}`,
        );
      }
      const offlineRemoteState = await page.evaluate(
        () =>
          (
            globalThis as typeof globalThis & {
              __embeddedHostedState: HostedDeviceState & {
                connectionState(): { local: string; remote: string };
              };
            }
          ).__embeddedHostedState.connectionState().remote,
      );

      const onlineEventStart = await page.evaluate(
        () =>
          (globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState })
            .__embeddedHostedState.events.length,
      );
      const onlineHintStartedAt = getTimerTime();
      await writePageNetwork(page, true);
      await waitForRemoteStatus(page, onlineEventStart, "starting");
      const onlineHintMs = getTimerTime() - onlineHintStartedAt;
      try {
        remoteId = await poll(async () => {
          const rows = (await hosted.query(listRootDocuments, {
            prefix: initialTitle,
          })) as unknown as Array<{ _id: string; title: string }>;
          return rows.find((row) => row.title === initialTitle)?._id;
        }, "offline mutation to reach Convex");
      } catch (error) {
        const diagnostic = await page.evaluate(async () => {
          const state = (
            globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
          ).__embeddedHostedState;
          return {
            dirtyHeads: await state.dirtyHeads(),
            errors: state.errors,
            events: state.events.slice(-80),
            idMappings: await state.idMappings(),
            remoteTickTotals: state.remoteTickTotals,
            rows: await state.rows(),
          };
        });
        throw new Error(
          `${error instanceof Error ? error.message : String(error)}: ${JSON.stringify(diagnostic)}`,
        );
      }
      await poll(
        async () =>
          await page.evaluate(async () => {
            const state = (
              globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
            ).__embeddedHostedState;
            return (await state.dirtyHeads()).length === 0;
          }),
        "first settlement to become durable",
      );

      observerPage = await context.newPage();
      observePageFailures(observerPage, failures);
      await installHostedDevicePage(observerPage, pageUrl, browserUrl, {
        device: "offline-protocol-observer",
        queryLimit: 100,
        remoteUrl,
        runId,
        storageId: `offline-protocol-observer-${runId}`,
      });
      try {
        await poll(
          async () =>
            await observerPage!.evaluate(async (title) => {
              const state = (
                globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
              ).__embeddedHostedState;
              const rows = await state.rows();
              return rows.length === 1 && rows[0]?.title === title ? true : undefined;
            }, initialTitle),
          "independent browser to pull the created document",
        );
      } catch (error) {
        const observerDiagnostic = await observerPage.evaluate(async () => {
          const state = (
            globalThis as typeof globalThis & {
              __embeddedHostedState: HostedDeviceState & {
                connectionState(): { local: string; remote: string };
              };
            }
          ).__embeddedHostedState;
          return {
            connection: state.connectionState(),
            dirtyHeads: await state.dirtyHeads(),
            errors: state.errors,
            events: state.events.slice(-150),
            idMappings: await state.idMappings(),
            projections: await state.projections(),
            remoteTickTotals: state.remoteTickTotals,
            rows: await state.rows(),
          };
        });
        throw new Error(
          `${error instanceof Error ? error.message : String(error)}: ${JSON.stringify(
            observerDiagnostic,
          )}`,
        );
      }

      const conflictEventStart = await page.evaluate(
        () =>
          (globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState })
            .__embeddedHostedState.events.length,
      );
      await writePageNetwork(page, false);
      await waitForRemoteInvalidation(page, conflictEventStart);
      await waitForRemoteStatus(page, conflictEventStart, "offline");
      await writeHostedDraft(page, localId, offlineTitle);
      const beforeConflict = (await hosted.query(listRootDocuments, {
        prefix: runId,
      })) as unknown as Array<{ _id: string; title: string }>;
      const hostedBeforeConflict = beforeConflict.find((row) => row._id === remoteId);
      if (hostedBeforeConflict?.title !== initialTitle) {
        throw new Error(
          `Supposedly offline edit reached Convex before conflict setup: ${hostedBeforeConflict?.title}`,
        );
      }
      // The deployment refuses every hosted authorship of a merge field: `title` is create-only, and
      // a direct hosted call carrying no Embedded-generated effect raises EMBEDDED_UNSUPPORTED. So
      // the authoritative edit comes from the second Embedded client, which stays online through
      // the window this device spends offline because the block above is per-page.
      const observerLocalId = await observerPage.evaluate(
        async () =>
          (
            await (
              globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
            ).__embeddedHostedState.one()
          )._id,
      );
      await writeHostedDraft(observerPage, observerLocalId, authoritativeTitle);
      await waitForHostedTitle(
        hosted,
        remoteId,
        authoritativeTitle,
        "the second client's authoritative edit to reach Convex",
      );

      // The offline window emits `starting` of its own while the loop retries under the pause, so
      // the reconnect is measured from a fresh index; reading from `conflictEventStart` would find
      // one of those and report a reconnect that has not happened yet.
      const reconnectEventStart = await page.evaluate(
        () =>
          (globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState })
            .__embeddedHostedState.events.length,
      );
      const conflictReconnectStartedAt = getTimerTime();
      await writePageNetwork(page, true);
      await waitForRemoteStatus(page, reconnectEventStart, "starting");
      const conflictStartingMs = getTimerTime() - conflictReconnectStartedAt;
      await waitForRemoteStatus(page, reconnectEventStart, "connected", REMOTE_STATE_DEADLINE_MS);
      const conflictConnectedMs = getTimerTime() - conflictReconnectStartedAt;
      let converged: { revisions: number; title: string };
      try {
        converged = await poll(
          async () =>
            await page.evaluate(async (title) => {
              const state = (
                globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
              ).__embeddedHostedState;
              const row = await state.one();
              const revisions = await state.revs(row._id);
              return row.title === title && revisions.length > 0
                ? { revisions: revisions.length, title: row.title }
                : undefined;
            }, authoritativeTitle),
          "authoritative pull and retained offline revision",
        );
      } catch (error) {
        const hostedHistory = remoteId
          ? await hosted
              .query(history, {
                where: { id: remoteId },
                paginationOpts: { cursor: null, numItems: 100 },
              })
              .catch((historyError) => ({
                error: historyError instanceof Error ? historyError.message : String(historyError),
              }))
          : null;
        const diagnostic = await page.evaluate(async () => {
          const state = (
            globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
          ).__embeddedHostedState;
          const rows = await state.rows();
          return {
            dirtyHeads: await state.dirtyHeads(),
            errors: state.errors,
            events: state.events.slice(-100),
            idMappings: await state.idMappings(),
            projections: await state.projections(),
            remoteTickTotals: state.remoteTickTotals,
            revisions: rows[0] ? await state.revs(rows[0]._id) : [],
            rows,
          };
        });
        throw new Error(
          `${error instanceof Error ? error.message : String(error)}: ${JSON.stringify({
            ...diagnostic,
            hostedHistory,
          })}`,
        );
      }
      const conflictAuthorityMs = getTimerTime() - conflictReconnectStartedAt;
      await waitForRemoteStatus(page, reconnectEventStart, "idle", REMOTE_STATE_DEADLINE_MS);
      const conflictIdleMs = getTimerTime() - conflictReconnectStartedAt;
      const remoteRows = (await hosted.query(listRootDocuments, {
        id: remoteId,
      })) as Array<{ title: string }>;
      if (!remoteRows.some((row) => row.title === authoritativeTitle)) {
        throw new Error("Offline replay overwrote the authoritative hosted revision.");
      }
      const observed = await poll(
        async () =>
          await observerPage!.evaluate(async (title) => {
            const state = (
              globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
            ).__embeddedHostedState;
            const rows = await state.rows();
            const row = rows.length === 1 ? rows[0] : undefined;
            if (!row) return undefined;
            const revisions = await state.revs(row._id);
            return row.title === title && revisions.length > 0
              ? { revisions: revisions.length, title: row.title }
              : undefined;
          }, authoritativeTitle),
        "independent browser to pull authority and conflict history",
      );
      const conflictStatuses = await readRemoteStatuses(page, conflictEventStart);
      await assertNoPageFailures([page, observerPage], failures);
      return {
        ...converged,
        conflictAuthorityMs,
        conflictConnectedMs,
        conflictIdleMs,
        conflictStartingMs,
        conflictStatuses,
        observed,
        offlineHintMs,
        offlineRemoteState,
        offlineStatuses,
        onlineHintMs,
      };
    } finally {
      await writePageNetwork(page, true).catch(() => undefined);
      if (remoteId) await hosted.mutation(remove, { id: remoteId }).catch(() => undefined);
      await observerPage
        ?.evaluate(async () => {
          await (
            globalThis as typeof globalThis & { __embeddedHostedState?: HostedDeviceState }
          ).__embeddedHostedState?.close();
        })
        .catch(() => undefined);
      await observerPage?.close().catch(() => undefined);
      await page
        .evaluate(async () => {
          await (
            globalThis as typeof globalThis & { __embeddedHostedState?: HostedDeviceState }
          ).__embeddedHostedState?.close();
        })
        .catch(() => undefined);
      await page.close().catch(() => undefined);
      if (ownsContext) await context.close().catch(() => undefined);
    }
  },
  embeddedOwnerHandoff: async (commandContext: unknown, remoteUrl: string, runId: string) => {
    const command = commandContext as PlaywrightCommandContext;
    const pageUrl = new URL("/__convex_embedded_page", command.page.url()).toString();
    const { context, ownsContext } = await openDurableContext(command, pageUrl);
    const owner = await context.newPage();
    const follower = await context.newPage();
    const lateFollower = await context.newPage();
    const pages = [owner, follower, lateFollower];
    const failures: string[] = [];
    for (const page of pages) observePageFailures(page, failures);
    const browserUrl = `/@fs${browserDistPath}?handoff=${getTimerTime()}`;
    const storageId = `owner-handoff-${runId}`;
    const initialTitle = `${runId}:owner`;
    const handoffTitle = `${runId}:follower`;
    const terminatedTitle = `${runId}:terminated-follower`;
    const hosted = new ConvexHttpClient(remoteUrl);
    const remove = makeFunctionReference<"mutation">("documents:del");
    let remoteId: string | undefined;
    try {
      await installHostedDevicePage(owner, pageUrl, browserUrl, {
        device: "owner-handoff-owner",
        queryLimit: 100,
        remoteUrl,
        runId,
        storageId,
      });
      await installHostedDevicePage(follower, pageUrl, browserUrl, {
        device: "owner-handoff-follower",
        queryLimit: 100,
        remoteUrl,
        runId,
        storageId,
      });

      await owner.evaluate(
        async (title) =>
          await (
            globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
          ).__embeddedHostedState.create(title),
        initialTitle,
      );
      remoteId = await poll(async () => {
        const rows = (await hosted.query(listRootDocuments, {
          prefix: initialTitle,
        })) as unknown as Array<{ _id: string; title: string }>;
        return rows.find((row) => row.title === initialTitle)?._id;
      }, "initial owner mutation to reach Convex");
      await poll(
        async () =>
          await follower.evaluate(async (title) => {
            const state = (
              globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
            ).__embeddedHostedState;
            const rows = await state.rows();
            return rows.length === 1 && rows[0]?.title === title ? true : undefined;
          }, initialTitle),
        "follower to observe the owner mutation",
        async () =>
          await follower.evaluate(async () => {
            const state = (
              globalThis as typeof globalThis & {
                __embeddedHostedState: HostedDeviceState & {
                  connectionState(): { local: string; remote: string };
                };
              }
            ).__embeddedHostedState;
            return {
              connection: state.connectionState(),
              devtoolsRows: (await state.allDevtoolsRows()).map((row) => row.title),
              errors: state.errors,
              events: state.events.slice(-100),
              remoteTickTotals: state.remoteTickTotals,
            };
          }),
      );

      const incumbent = await poll(
        async () =>
          await follower.evaluate(() => {
            const events = (
              globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
            ).__embeddedHostedState.events;
            for (let index = events.length - 1; index >= 0; index -= 1) {
              const event = events[index];
              const detail = event?.detail as
                | { generation?: number; incarnation?: string; sequence?: number }
                | undefined;
              if (
                event?.type === "remote" &&
                typeof detail?.incarnation === "string" &&
                (event.status === "connected" || event.status === "idle")
              ) {
                return {
                  generation: detail.generation,
                  incarnation: detail.incarnation,
                  sequence: detail.sequence,
                  status: event.status,
                };
              }
            }
            return undefined;
          }),
        "follower to receive the incumbent leader incarnation",
      );

      await owner.evaluate(() => globalThis.dispatchEvent(new Event("pagehide")));
      await poll(
        async () =>
          await owner.evaluate(async () => {
            const state = (
              globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
            ).__embeddedHostedState;
            try {
              await state.rows();
              return undefined;
            } catch {
              return true;
            }
          }),
        "page-hidden owner to stop accepting storage requests",
      );
      const followerLocalId = await follower.evaluate(async () => {
        const state = (
          globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
        ).__embeddedHostedState;
        return (await state.one())._id;
      });
      await writeHostedDraft(follower, followerLocalId, handoffTitle);

      await waitForHostedTitle(
        hosted,
        remoteId,
        handoffTitle,
        "promoted follower mutation to reach Convex",
      );
      const temporaryStorage = await follower.evaluate(() =>
        (
          globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
        ).__embeddedHostedState.events.some(
          (event) => event.type === "runtime" && event.degradation === "temporary-storage",
        ),
      );
      const replacement = await poll(
        async () =>
          await follower.evaluate(
            ({ allowSame, incumbentIncarnation }) => {
              const state = (
                globalThis as typeof globalThis & {
                  __embeddedHostedState: HostedDeviceState & {
                    connectionState(): { local: string; remote: string };
                  };
                }
              ).__embeddedHostedState;
              if (state.connectionState().remote !== "ready") return undefined;
              let firstSequence: number | undefined;
              let ready:
                | {
                    generation?: number;
                    incarnation: string;
                    sequence?: number;
                    status: string;
                  }
                | undefined;
              for (let index = 0; index < state.events.length; index += 1) {
                const event = state.events[index];
                const detail = event?.detail as
                  | { generation?: number; incarnation?: string; sequence?: number }
                  | undefined;
                if (
                  event?.type === "remote" &&
                  typeof detail?.incarnation === "string" &&
                  (allowSame || detail.incarnation !== incumbentIncarnation)
                ) {
                  firstSequence ??= detail.sequence;
                  if (event.status === "idle") {
                    ready = {
                      generation: detail.generation,
                      incarnation: detail.incarnation,
                      sequence: detail.sequence,
                      status: event.status,
                    };
                  }
                }
              }
              return ready ? { ...ready, firstSequence } : undefined;
            },
            { allowSame: temporaryStorage, incumbentIncarnation: incumbent.incarnation },
          ),
        "promoted follower incarnation to reach ready",
        async () =>
          await follower.evaluate(() => {
            const state = (
              globalThis as typeof globalThis & {
                __embeddedHostedState: HostedDeviceState & {
                  connectionState(): { local: string; remote: string };
                };
              }
            ).__embeddedHostedState;
            return {
              connection: state.connectionState(),
              errors: state.errors,
              events: state.events.slice(-100),
              remoteTickTotals: state.remoteTickTotals,
            };
          }),
      );

      await installHostedDevicePage(lateFollower, pageUrl, browserUrl, {
        device: "owner-handoff-late-follower",
        queryLimit: 100,
        remoteUrl,
        runId,
        storageId,
      });
      const lateTitle = await poll(
        async () =>
          await lateFollower.evaluate(async (title) => {
            const state = (
              globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
            ).__embeddedHostedState;
            const rows = await state.rows();
            return rows.length === 1 && rows[0]?.title === title ? rows[0].title : undefined;
          }, handoffTitle),
        "late follower to converge after ownership handoff",
      );
      await follower.close();
      const lateFollowerLocalId = await lateFollower.evaluate(async () => {
        const state = (
          globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
        ).__embeddedHostedState;
        return (await state.one())._id;
      });
      await writeHostedDraft(lateFollower, lateFollowerLocalId, terminatedTitle);
      await waitForHostedTitle(
        hosted,
        remoteId,
        terminatedTitle,
        "second promoted follower mutation to reach Convex",
      );
      const secondReplacement = await poll(
        async () =>
          await lateFollower.evaluate((previousIncarnation) => {
            const state = (
              globalThis as typeof globalThis & {
                __embeddedHostedState: HostedDeviceState & {
                  connectionState(): { local: string; remote: string };
                };
              }
            ).__embeddedHostedState;
            if (state.connectionState().remote !== "ready") return undefined;
            let firstSequence: number | undefined;
            let ready:
              | {
                  generation?: number;
                  incarnation: string;
                  sequence?: number;
                  status: string;
                }
              | undefined;
            for (const event of state.events) {
              const detail = event.detail as
                | { generation?: number; incarnation?: string; sequence?: number }
                | undefined;
              if (
                event.type !== "remote" ||
                typeof detail?.incarnation !== "string" ||
                detail.incarnation === previousIncarnation
              ) {
                continue;
              }
              firstSequence ??= detail.sequence;
              if (event.status === "idle") {
                ready = {
                  generation: detail.generation,
                  incarnation: detail.incarnation,
                  sequence: detail.sequence,
                  status: event.status,
                };
              }
            }
            return ready ? { ...ready, firstSequence } : undefined;
          }, replacement.incarnation),
        "replacement after owner termination to reach ready",
      );
      const finalTitle = await lateFollower.evaluate(async () => {
        const state = (
          globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
        ).__embeddedHostedState;
        return (await state.one()).title;
      });
      await assertNoPageFailures([lateFollower], failures);
      return {
        finalTitle,
        incumbent,
        lateTitle,
        replacement,
        secondReplacement,
        temporaryStorage,
      };
    } finally {
      if (remoteId) await hosted.mutation(remove, { id: remoteId }).catch(() => undefined);
      await disposeBrowserPages(pages, async (page) =>
        page.evaluate(async () => {
          await (
            globalThis as typeof globalThis & { __embeddedHostedState?: HostedDeviceState }
          ).__embeddedHostedState?.close();
        }),
      );
      if (ownsContext) await context.close().catch(() => undefined);
    }
  },
  embeddedMultiPage: async (commandContext: unknown, channel: string) => {
    const context = commandContext as PlaywrightCommandContext;
    const { browserUrl, pageUrl } = embeddedPageUrls(context);
    const pageA = await context.context.newPage();
    const pageB = await context.context.newPage();
    try {
      await installEmbeddedPage(pageA, pageUrl, browserUrl, channel);
      await installEmbeddedPage(pageB, pageUrl, browserUrl, channel);
      await pageA.evaluate(async () => {
        const state = (
          globalThis as typeof globalThis & {
            __embeddedPageState: EmbeddedPageState;
          }
        ).__embeddedPageState;
        await state.writeDocument("from-a");
      });
      await pageB.waitForFunction(() => {
        const state = (
          globalThis as typeof globalThis & {
            __embeddedPageState?: EmbeddedPageState;
          }
        ).__embeddedPageState;
        return state?.updates.some((rows) => rows.some((row) => row.text === "from-a"));
      });
      await pageA.close();
      await pageB.evaluate(async () => {
        const state = (
          globalThis as typeof globalThis & {
            __embeddedPageState: EmbeddedPageState;
          }
        ).__embeddedPageState;
        await state.writeDocument("from-b-after-close");
      });
      await pageB.waitForFunction(() => {
        const state = (
          globalThis as typeof globalThis & {
            __embeddedPageState?: EmbeddedPageState;
          }
        ).__embeddedPageState;
        return state?.updates.some((rows) => rows.some((row) => row.text === "from-b-after-close"));
      });
    } finally {
      await pageA.close().catch(() => undefined);
      await pageB.close().catch(() => undefined);
    }
  },
  embeddedRemoteDocumentMatches: async (
    _commandContext: unknown,
    url: string,
    slug: string,
    title: string,
  ) => {
    const client = new ConvexHttpClient(url);
    const rows = await client.query(listRootDocuments, { prefix: slug });
    return rows.some((row) => row.slug === slug && row.title === title);
  },
  embeddedRemoteDocumentExists: async (_commandContext: unknown, url: string, slug: string) => {
    const client = new ConvexHttpClient(url);
    const rows = await client.query(listRootDocuments, { prefix: slug });
    return rows.some((row) => row.slug === slug);
  },
  embeddedRemoteDocumentDeleteBySlug: async (
    _commandContext: unknown,
    url: string,
    slug: string,
  ) => {
    const client = new ConvexHttpClient(url);
    const remove = makeFunctionReference<"mutation">("documents:del");
    const rows = await client.query(listRootDocuments, { limit: 8, prefix: slug });
    const failures: string[] = [];
    let removed = 0;
    for (const row of rows) {
      if (row.slug !== slug) continue;
      try {
        await client.mutation(remove, { id: row._id });
        removed += 1;
      } catch (error) {
        failures.push(`${row._id}: ${error instanceof Error ? error.message : String(error)}`);
      }
    }
    if (failures.length > 0) {
      throw new Error(
        `hosted fixture cleanup could not delete every row for ${slug}: ${failures.join("; ")}`,
      );
    }
    return removed;
  },
  embeddedMultiPageStress: async (commandContext: unknown, channel: string) => {
    const context = commandContext as PlaywrightCommandContext;
    const { browserUrl, pageUrl } = embeddedPageUrls(context);
    const pages = await Promise.all([
      context.context.newPage(),
      context.context.newPage(),
      context.context.newPage(),
    ]);
    const closed = new Set<import("playwright").Page>();
    const failures: string[] = [];
    const expected = new Set<string>();
    for (const page of pages) observePageFailures(page, failures);
    try {
      await Promise.all(
        pages.map((page) =>
          installEmbeddedPage(page, pageUrl, browserUrl, channel, {
            clearStorageId: true,
          }),
        ),
      );
      await Promise.all(
        pages.map((page, index) => sendPageMessage(page, `initial-${index}`, expected)),
      );
      await waitForPageBodies(pages, expected);

      void pages[0]
        .evaluate(async () => {
          const state = (
            globalThis as typeof globalThis & {
              __embeddedPageState: EmbeddedPageState;
            }
          ).__embeddedPageState;
          await state.writeDocument("closing-page");
        })
        .catch(() => undefined);
      await pages[0].close();
      closed.add(pages[0]);

      const active = [pages[1], pages[2]];
      for (let index = 0; index < 12; index += 1) {
        await sendPageMessage(active[index % active.length], `stress-${index}`, expected);
        if (index === 5) {
          await active[1].reload();
          await installEmbeddedPage(active[1], pageUrl, browserUrl, channel);
        }
        await waitForPageBodies(active, expected);
      }

      const fresh = await context.context.newPage();
      pages.push(fresh);
      observePageFailures(fresh, failures);
      await installEmbeddedPage(fresh, pageUrl, browserUrl, channel);
      await waitForPageBodies([fresh], expected);
      await assertNoPageFailures(
        pages.filter((page) => !closed.has(page)),
        failures,
      );
    } finally {
      await Promise.all(
        pages
          .filter((page) => !closed.has(page))
          .map((page) => page.close().catch(() => undefined)),
      );
    }
  },
  embeddedWatchOnlyLateSubscriber: async (commandContext: unknown, channel: string) => {
    const context = commandContext as PlaywrightCommandContext;
    const { browserUrl, pageUrl } = embeddedPageUrls(context);
    const pageA = await context.context.newPage();
    const pageB = await context.context.newPage();
    const pageC = await context.context.newPage();
    const pages = [pageA, pageB, pageC];
    const failures: string[] = [];
    for (const page of pages) observePageFailures(page, failures);
    const expected = new Set<string>();
    try {
      await installEmbeddedPage(pageA, pageUrl, browserUrl, channel, {
        initialQuery: false,
      });
      await installEmbeddedPage(pageB, pageUrl, browserUrl, channel, {
        initialQuery: false,
      });
      await sendPageMessage(pageA, "watch-only-seed", expected);
      await waitForPageBodies([pageA, pageB], expected);

      await installEmbeddedPage(pageC, pageUrl, browserUrl, channel, {
        initialQuery: false,
      });
      await waitForPageBodies([pageC], expected);

      await pageC.reload();
      await installEmbeddedPage(pageC, pageUrl, browserUrl, channel, {
        initialQuery: false,
      });
      await waitForPageBodies([pageC], expected);

      await pageA.reload();
      await installEmbeddedPage(pageA, pageUrl, browserUrl, channel, {
        initialQuery: false,
      });
      await waitForPageBodies([pageA, pageB, pageC], expected);
      await assertNoPageFailures(pages, failures);
    } finally {
      await Promise.all(pages.map((page) => page.close().catch(() => undefined)));
    }
  },
};

function embeddedPageUrls(context: PlaywrightCommandContext): {
  browserUrl: string;
  pageUrl: string;
} {
  return {
    browserUrl: `/@fs${browserDistPath}`,
    pageUrl: new URL("/__convex_embedded_page", context.page.url()).toString(),
  };
}

/**
 * Takes one page off replication without touching the context it shares with another page.
 *
 * `navigator.onLine` and the `offline`/`online` events are the whole of what the client reads:
 * the hint closes the live socket, refuses to count a reconnect while it holds, and suspends the
 * replication loop, so nothing this device authors reaches the deployment until it is released.
 * `onLine` is stubbed rather than merely signalled because the client re-reads it every few
 * seconds and releases the hint the moment it disagrees.
 *
 * This is not weaker than the `context.setOffline` it replaces. The client's socket lives in a
 * dedicated worker, and the worker's socket reconnects through a context-wide `setOffline` on both
 * engines — the device's own `worker:remote:transport:connect:open` lands inside the offline window
 * — so the pause was always what isolated this device and the network cut never was. It is per-page
 * by construction, which the observer needs and which Playwright offers no other way to get: page
 * routing (`page.routeWebSocket`) does not see a worker's socket at all.
 */
async function writeHostedDraft(
  page: import("playwright").Page,
  id: string,
  title: string,
): Promise<void> {
  await page.evaluate(
    async ({ id, title }) =>
      await (
        globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
      ).__embeddedHostedState.writeDraft(id, title),
    { id, title },
  );
}

async function waitForHostedTitle(
  hosted: ConvexHttpClient,
  id: string | undefined,
  title: string,
  label: string,
): Promise<void> {
  await poll(async () => {
    const rows = (await hosted.query(listRootDocuments, {
      id,
    })) as unknown as Array<{ title: string }>;
    return rows.some((row) => row.title === title) ? true : undefined;
  }, label);
}

async function readRemoteStatuses(page: import("playwright").Page, start: number) {
  return await page.evaluate(
    (start) =>
      (
        globalThis as typeof globalThis & { __embeddedHostedState: HostedDeviceState }
      ).__embeddedHostedState.events
        .slice(start)
        .filter((event) => event.type === "remote")
        .map((event) => event.status),
    start,
  );
}

async function writePageNetwork(page: import("playwright").Page, online: boolean): Promise<void> {
  await page.evaluate((value) => {
    Object.defineProperty(navigator, "onLine", { configurable: true, get: () => value });
    globalThis.dispatchEvent(new Event(value ? "online" : "offline"));
  }, online);
}
