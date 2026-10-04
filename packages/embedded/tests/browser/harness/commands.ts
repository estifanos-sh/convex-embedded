import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { getTimerTime } from "../../../src/lib/time.js";
import { browserDistPath } from "../../config/paths.js";
import { coordinationCommands } from "./coordination.js";
import { shellCommands } from "./shell.js";
import {
  openDurableContext,
  poll,
  REMOTE_STATE_DEADLINE_MS,
  waitForRemoteInvalidation,
  waitForRemoteStatus,
  within,
} from "../../testkit/browser/context.js";
import { playwright, type PlaywrightCommandContext } from "../../testkit/browser/context.js";
import { listRootDocuments } from "../../testkit/browser/functions.js";
import { installHostedDevicePage } from "../../testkit/browser/hostedPage.js";
import {
  assertNoPageFailures,
  disposeBrowserPages,
  installEmbeddedPage,
  observePageFailures,
  sendPageMessage,
  waitForPageBodies,
} from "../../testkit/browser/page.js";

export const browserCommands = {
  ...coordinationCommands,
  ...shellCommands,
  embeddedOfflineConflictReconnect: async (
    commandContext: unknown,
    remoteUrl: string,
    runId: string,
  ) => {
    const command = playwright(commandContext);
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
    // Both edits rewrite the collaborative title from the same base, so the title merges their
    // character edits (no fixed text); `updatedAt` is plain and the later sync, the offline
    // device's, wins it. Converged is the device holding the deployment's title, both edits in it.
    const merged = (title: string | undefined) =>
      title !== undefined && title !== initialTitle && title !== authoritativeTitle;
    let remoteId: string | undefined;
    try {
      await installHostedDevicePage(page, pageUrl, browserUrl, {
        device: "offline-protocol",
        queryLimit: 100,
        remoteUrl,
        runId,
        storageId: `offline-protocol-${runId}`,
      });

      const eventStart = await page.evaluate(() => globalThis.__embeddedHostedState.events.length);
      await writePageNetwork(page, false);
      await waitForRemoteInvalidation(page, eventStart);
      const localId = await page.evaluate(
        async (title) => await globalThis.__embeddedHostedState.create(title),
        initialTitle,
      );
      const offlineStatuses = await readRemoteStatuses(page, eventStart);
      if (!offlineStatuses.includes("offline")) {
        throw new Error(
          `Network loss never invalidated remote readiness: ${JSON.stringify(offlineStatuses)}`,
        );
      }
      const offlineRemoteState = await page.evaluate(
        () => globalThis.__embeddedHostedState.connectionState().remote,
      );

      const onlineEventStart = await page.evaluate(
        () => globalThis.__embeddedHostedState.events.length,
      );
      await writePageNetwork(page, true);
      await waitForRemoteStatus(page, onlineEventStart, "starting");
      try {
        remoteId = await poll(async () => {
          const rows = await hosted.query(listRootDocuments, { prefix: initialTitle });
          return rows.find((row) => row.title === initialTitle)?._id;
        }, "offline mutation to reach Convex");
      } catch (error) {
        const diagnostic = await page.evaluate(async () => {
          const state = globalThis.__embeddedHostedState;
          return {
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
      const observer = await context.newPage();
      observerPage = observer;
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
            await observer.evaluate(async (title) => {
              const state = globalThis.__embeddedHostedState;
              const rows = await state.rows();
              return rows.length === 1 && rows[0]?.title === title ? true : undefined;
            }, initialTitle),
          "independent browser to pull the created document",
        );
      } catch (error) {
        const observerDiagnostic = await observerPage.evaluate(async () => {
          const state = globalThis.__embeddedHostedState;
          return {
            connection: state.connectionState(),
            errors: state.errors,
            events: state.events.slice(-150),
            idMappings: await state.idMappings(),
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
      await poll(
        async () =>
          await observer.evaluate(() =>
            globalThis.__embeddedHostedState.remoteTickTotals.pullAttempted > 0 ? true : undefined,
          ),
        "independent document watch to pull before conflict",
      );

      const conflictEventStart = await page.evaluate(
        () => globalThis.__embeddedHostedState.events.length,
      );
      await writePageNetwork(page, false);
      await waitForRemoteInvalidation(page, conflictEventStart);
      await waitForRemoteStatus(page, conflictEventStart, "offline");
      await writeHostedDraft(page, localId, offlineTitle);
      const beforeConflict = await hosted.query(listRootDocuments, { prefix: runId });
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
        async () => (await globalThis.__embeddedHostedState.one())._id,
      );
      await writeHostedDraft(observerPage, observerLocalId, authoritativeTitle);
      await waitForHostedTitle(
        hosted,
        remoteId,
        authoritativeTitle,
        "the second client's authoritative edit to reach Convex",
        observerPage,
      );

      // The offline window emits `starting` of its own while the loop retries under the pause, so
      // the reconnect is measured from a fresh index; reading from `conflictEventStart` would find
      // one of those and report a reconnect that has not happened yet.
      const reconnectEventStart = await page.evaluate(
        () => globalThis.__embeddedHostedState.events.length,
      );
      await writePageNetwork(page, true);
      await waitForRemoteStatus(page, reconnectEventStart, "starting");
      await waitForRemoteStatus(page, reconnectEventStart, "connected", REMOTE_STATE_DEADLINE_MS);
      let converged: { revisions: number; title: string };
      try {
        converged = await poll(async () => {
          const hostedTitle = (await hosted.query(listRootDocuments, { id: remoteId }))[0]?.title;
          if (!merged(hostedTitle)) return undefined;
          return await page.evaluate(async (title) => {
            const state = globalThis.__embeddedHostedState;
            const row = await state.one();
            const revisions = await state.revs(row._id);
            return row.title === title
              ? { revisions: revisions.length, title: row.title }
              : undefined;
          }, hostedTitle);
        }, "the offline write's replay and the authoritative edit merged");
      } catch (error) {
        const hostedHistory = remoteId
          ? await hosted
              .query(history, {
                where: { id: remoteId },
                paginationOpts: { cursor: null, numItems: 64 },
              })
              .catch((historyError) => ({
                error: historyError instanceof Error ? historyError.message : String(historyError),
              }))
          : null;
        const diagnostic = await page.evaluate(async () => {
          const state = globalThis.__embeddedHostedState;
          const rows = await state.rows();
          return {
            errors: state.errors,
            events: state.events
              .slice(-100)
              .filter((event) => event.type === "remote" || event.error),
            idMappings: await state.idMappings(),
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
      await waitForRemoteStatus(page, reconnectEventStart, "idle", REMOTE_STATE_DEADLINE_MS);
      const remoteRows = await hosted.query(listRootDocuments, { id: remoteId });
      if (!remoteRows.some((row) => row.title === converged.title && merged(row.title))) {
        const diagnostic = await page.evaluate(async () => {
          const state = globalThis.__embeddedHostedState;
          const rows = await state.rows();
          return {
            errors: state.errors,
            events: state.events.slice(-120),
            remoteTickTotals: state.remoteTickTotals,
            revisions: rows[0] ? await state.revs(rows[0]._id) : [],
            rows,
          };
        });
        // An empty answer is a row something else deleted under the test (a wipe of the shared
        // deployment), never a replay that overwrote it.
        const what =
          remoteRows.length === 0
            ? "The hosted row left the deployment during the test"
            : "The deployment's title is not the one the device converged on";
        throw new Error(`${what}: ${JSON.stringify({ ...diagnostic, converged, remoteRows })}`);
      }
      const observed = await poll(
        async () =>
          await observer.evaluate(async (title) => {
            const state = globalThis.__embeddedHostedState;
            const rows = await state.rows();
            const row = rows.length === 1 ? rows[0] : undefined;
            if (!row) return undefined;
            const revisions = await state.revs(row._id);
            return row.title === title
              ? { revisions: revisions.length, title: row.title }
              : undefined;
          }, converged.title),
        "independent browser to pull the converged row",
      );
      const conflictStatuses = await readRemoteStatuses(page, conflictEventStart);
      await assertNoPageFailures([page, observerPage], failures);
      return {
        ...converged,
        conflictStatuses,
        observed,
        offlineRemoteState,
        offlineStatuses,
      };
    } finally {
      await writePageNetwork(page, true).catch(() => undefined);
      if (remoteId) await hosted.mutation(remove, { id: remoteId }).catch(() => undefined);
      await observerPage
        ?.evaluate(async () => {
          await globalThis.__embeddedHostedState?.close();
        })
        .catch(() => undefined);
      await observerPage?.close().catch(() => undefined);
      await page
        .evaluate(async () => {
          await globalThis.__embeddedHostedState?.close();
        })
        .catch(() => undefined);
      await page.close().catch(() => undefined);
      if (ownsContext) await context.close().catch(() => undefined);
    }
  },
  embeddedOwnerHandoff: async (commandContext: unknown, remoteUrl: string, runId: string) => {
    const command = playwright(commandContext);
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
      await within(
        installHostedDevicePage(owner, pageUrl, browserUrl, {
          device: "owner-handoff-owner",
          queryLimit: 100,
          remoteUrl,
          runId,
          storageId,
        }),
        "the owner page to open",
      );
      await within(
        installHostedDevicePage(follower, pageUrl, browserUrl, {
          device: "owner-handoff-follower",
          queryLimit: 100,
          remoteUrl,
          runId,
          storageId,
        }),
        "the follower page to open",
      );

      await within(
        owner.evaluate(
          async (title) => await globalThis.__embeddedHostedState.create(title),
          initialTitle,
        ),
        "the owner's create mutation",
      );
      remoteId = await poll(async () => {
        const rows = await hosted.query(listRootDocuments, { prefix: initialTitle });
        return rows.find((row) => row.title === initialTitle)?._id;
      }, "initial owner mutation to reach Convex");
      await poll(
        async () =>
          await follower.evaluate(async (title) => {
            const state = globalThis.__embeddedHostedState;
            const rows = await state.rows();
            return rows.length === 1 && rows[0]?.title === title ? true : undefined;
          }, initialTitle),
        "follower to observe the owner mutation",
        async () =>
          await follower.evaluate(async () => {
            const state = globalThis.__embeddedHostedState;
            return {
              connection: state.connectionState(),
              devtoolsRows: (await state.allDevtoolsRows()).map((row) => row.title),
              errors: state.errors,
              events: state.events.slice(-100),
              remoteTickTotals: state.remoteTickTotals,
            };
          }),
      );

      await owner.evaluate(() => globalThis.dispatchEvent(new Event("pagehide")));
      await poll(
        async () =>
          await owner.evaluate(async () => {
            const state = globalThis.__embeddedHostedState;
            try {
              await state.rows();
              return undefined;
            } catch {
              return true;
            }
          }),
        "page-hidden owner to stop accepting storage requests",
      );
      const followerLocalId = await within(
        follower.evaluate(async () => {
          const state = globalThis.__embeddedHostedState;
          return (await state.one())._id;
        }),
        "the follower to read its row after the owner stopped",
      );
      // The promoted leader reports idle before it holds any write of its own, so the settle
      // it is judged by is counted from the write.
      const followerHandoffStart = await follower.evaluate(
        () => globalThis.__embeddedHostedState.events.length,
      );
      await within(
        writeHostedDraft(follower, followerLocalId, handoffTitle),
        "the promoted follower's draft mutation",
      );

      const followerPublished = await waitForHostedTitle(
        hosted,
        remoteId,
        handoffTitle,
        "promoted follower mutation to reach Convex",
        follower,
      );
      await waitForRemoteStatus(follower, followerHandoffStart, "idle", REMOTE_STATE_DEADLINE_MS);

      await within(
        installHostedDevicePage(lateFollower, pageUrl, browserUrl, {
          device: "owner-handoff-late-follower",
          queryLimit: 100,
          remoteUrl,
          runId,
          storageId,
        }),
        "the late follower page to open",
      );
      const lateTitle = await poll(
        async () =>
          await lateFollower.evaluate(async (title) => {
            const state = globalThis.__embeddedHostedState;
            const rows = await state.rows();
            return rows.length === 1 && rows[0]?.title === title ? rows[0].title : undefined;
          }, handoffTitle),
        "late follower to converge after ownership handoff",
      );
      const ledRow = await lateFollower.evaluate(
        async () => await globalThis.__embeddedHostedState.one(),
      );
      await follower.close();
      const lateFollowerRow = await within(
        lateFollower.evaluate(async () => {
          const state = globalThis.__embeddedHostedState;
          return await state.one();
        }),
        "the late follower to read its row after the follower closed",
      );
      if (lateFollowerRow.title !== handoffTitle) {
        throw new Error(
          `The late follower read ${lateFollowerRow.title} once it led, after reading ${handoffTitle} through the closed leader.`,
        );
      }
      const lateFollowerLocalId = lateFollowerRow._id;
      const lateHandoffStart = await lateFollower.evaluate(
        () => globalThis.__embeddedHostedState.events.length,
      );
      await within(
        writeHostedDraft(lateFollower, lateFollowerLocalId, terminatedTitle),
        "the second promoted follower's draft mutation",
      );
      const secondPublication = await waitForHostedTitle(
        hosted,
        remoteId,
        terminatedTitle,
        `second promoted follower mutation to reach Convex after reading ${JSON.stringify(ledRow)} through the closed leader and ${JSON.stringify(lateFollowerRow)} once leading`,
        lateFollower,
      );
      await waitForRemoteStatus(lateFollower, lateHandoffStart, "idle", REMOTE_STATE_DEADLINE_MS);
      const finalTitle = await within(
        lateFollower.evaluate(async () => {
          const state = globalThis.__embeddedHostedState;
          return (await state.one()).title;
        }),
        "the late follower's final read",
      );
      await assertNoPageFailures([lateFollower], failures);
      return {
        finalTitle,
        followerPublished,
        lateTitle,
        ownerStopped: true,
        secondPublication,
      };
    } finally {
      if (remoteId) await hosted.mutation(remove, { id: remoteId }).catch(() => undefined);
      await disposeBrowserPages(pages, async (page) =>
        page.evaluate(async () => {
          await globalThis.__embeddedHostedState?.close();
        }),
      );
      if (ownsContext) await context.close().catch(() => undefined);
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
  embeddedMultiPageStress: async (commandContext: unknown, channel: string) => {
    const context = playwright(commandContext);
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
      await within(
        Promise.all(
          pages.map((page) =>
            installEmbeddedPage(page, pageUrl, browserUrl, channel, {
              clearStorageId: true,
            }),
          ),
        ),
        "three pages to install",
      );
      await within(
        Promise.all(
          pages.map((page, index) => sendPageMessage(page, `initial-${index}`, expected)),
        ),
        "each page's first write",
      );
      await within(waitForPageBodies(pages, expected), "every page to see the first writes");

      void pages[0]
        .evaluate(async () => {
          const state = globalThis.__embeddedPageState;
          await state.writeDocument("closing-page");
        })
        .catch(() => undefined);
      await within(pages[0].close(), "the first page to close");
      closed.add(pages[0]);

      const active = [pages[1], pages[2]];
      for (let index = 0; index < 12; index += 1) {
        await within(
          sendPageMessage(active[index % active.length], `stress-${index}`, expected),
          `stress write ${index}`,
        );
        if (index === 5) {
          await within(active[1].reload(), "the reloaded page to navigate");
          await within(
            installEmbeddedPage(active[1], pageUrl, browserUrl, channel),
            "the reloaded page to install",
          );
        }
        await within(waitForPageBodies(active, expected), `stress bodies ${index}`);
      }

      const fresh = await context.context.newPage();
      pages.push(fresh);
      observePageFailures(fresh, failures);
      await within(
        installEmbeddedPage(fresh, pageUrl, browserUrl, channel),
        "the fresh page to install",
      );
      await within(waitForPageBodies([fresh], expected), "the fresh page to catch up");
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
    const context = playwright(commandContext);
    const { browserUrl, pageUrl } = embeddedPageUrls(context);
    const pageA = await context.context.newPage();
    const pageB = await context.context.newPage();
    const pageC = await context.context.newPage();
    const pages = [pageA, pageB, pageC];
    const failures: string[] = [];
    for (const page of pages) observePageFailures(page, failures);
    const expected = new Set<string>();
    try {
      await within(
        installEmbeddedPage(pageA, pageUrl, browserUrl, channel, {
          initialQuery: false,
        }),
        "watch-only step 1: installEmbeddedPage",
      );
      await within(
        installEmbeddedPage(pageB, pageUrl, browserUrl, channel, {
          initialQuery: false,
        }),
        "watch-only step 2: installEmbeddedPage",
      );
      await within(
        sendPageMessage(pageA, "watch-only-seed", expected),
        "watch-only step 3: sendPageMessage",
      );
      await within(
        waitForPageBodies([pageA, pageB], expected),
        "watch-only step 4: waitForPageBodies",
      );

      await within(
        installEmbeddedPage(pageC, pageUrl, browserUrl, channel, {
          initialQuery: false,
        }),
        "watch-only step 5: installEmbeddedPage",
      );
      await within(waitForPageBodies([pageC], expected), "watch-only step 6: waitForPageBodies");

      await within(pageC.reload(), "watch-only step 7: pageC.reload");
      await within(
        installEmbeddedPage(pageC, pageUrl, browserUrl, channel, {
          initialQuery: false,
        }),
        "watch-only step 8: installEmbeddedPage",
      );
      await within(waitForPageBodies([pageC], expected), "watch-only step 9: waitForPageBodies");

      await within(pageA.reload(), "watch-only step 10: pageA.reload");
      await within(
        installEmbeddedPage(pageA, pageUrl, browserUrl, channel, {
          initialQuery: false,
        }),
        "watch-only step 11: installEmbeddedPage",
      );
      await within(
        waitForPageBodies([pageA, pageB, pageC], expected),
        "watch-only step 12: waitForPageBodies",
      );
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
    async ({ id, title }) => await globalThis.__embeddedHostedState.writeDraft(id, title),
    { id, title },
  );
}

async function waitForHostedTitle(
  hosted: ConvexHttpClient,
  id: string | undefined,
  title: string,
  label: string,
  page: import("playwright").Page,
): Promise<string> {
  return await poll(
    async () => {
      const rows = await hosted.query(listRootDocuments, { id });
      return rows.find((row) => row.title === title)?.title;
    },
    label,
    async () => ({
      hosted: await hosted.query(listRootDocuments, { id }),
      page: await page.evaluate(async () => {
        const state = globalThis.__embeddedHostedState;
        return {
          connection: state.connectionState(),
          errors: state.errors,
          events: state.events.slice(-200),
          remoteTickTotals: state.remoteTickTotals,
          rows: await state.rows(),
        };
      }),
    }),
  );
}

async function readRemoteStatuses(page: import("playwright").Page, start: number) {
  return await page.evaluate(
    (start) =>
      globalThis.__embeddedHostedState.events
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
