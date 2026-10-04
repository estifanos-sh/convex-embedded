import { browserDistPath } from "../../config/paths.js";
import {
  playwright,
  poll,
  within,
  type PlaywrightCommandContext,
} from "../../testkit/browser/context.js";
import {
  installEmbeddedPage,
  observePageFailures,
  waitForPageBodies,
} from "../../testkit/browser/page.js";

type Page = import("playwright").Page;

/** The scope's storage-owner lock as one page sees it: who holds it, who waits, and who asks. */
interface LockReport {
  held: string[];
  me: string;
  pending: number;
}

interface Scope {
  browserUrl: string;
  context: PlaywrightCommandContext;
  failures: string[];
  pageUrl: string;
  pages: Page[];
}

export const coordinationCommands = {
  /**
   * Every tab writes, then followers reset at once: the leader deletes the store and reopens it,
   * and every tab finds it empty, with no pending write, and keeps working.
   */
  embeddedResetFromFollower: async (
    commandContext: unknown,
    channel: string,
    shape: { tabs: number; writes: number[]; resetters: number },
  ) => {
    const scope = open(commandContext);
    const tabs = await pages(scope, shape.tabs);
    try {
      // The store is this test's own: the origin's default one keeps what earlier files left,
      // and the pending counts below are this test's writes alone.
      const [first] = tabs;
      if (first === undefined) throw new Error("no tab");
      await first.goto(scope.pageUrl);
      await first.evaluate(
        (id) => localStorage.setItem("convex-embedded.storageId", id),
        storageId(channel),
      );
      for (const tab of tabs) await within(install(scope, tab, channel), "a tab to open", 30_000);
      const [leader, ...followers] = await roles(...tabs);
      if (leader === undefined) throw new Error("no leader");
      const before = new Set<string>();
      for (const [index, tab] of [leader, ...followers].entries()) {
        for (let at = 0; at < (shape.writes[index] ?? 0); at += 1) {
          await write(tab, `before-${index}-${at}`, before);
        }
      }
      if (before.size > 0) await waitForPageBodies(tabs, before);
      const pendingBefore = await within(
        Promise.all(tabs.map((tab) => idMappings(tab))),
        "the id mappings before the reset",
      );
      const resets = Promise.all(
        followers
          .slice(0, shape.resetters)
          .map((tab) =>
            tab.evaluate(async () => await globalThis.__embeddedPageState.client.reset()),
          ),
      );
      try {
        await within(resets, "the followers' resets to resolve");
      } catch (error) {
        const states = await Promise.all(
          tabs.map((tab) =>
            within(
              tab.evaluate(() => ({
                connection: globalThis.__embeddedPageState.client.connection.get(),
                errors: globalThis.__embeddedPageState.errors,
              })),
              "a tab's state",
              5_000,
            ).catch((cause: unknown) => String(cause)),
          ),
        );
        const locks = await Promise.all(
          tabs.map((tab) => within(lockReport(tab), "locks", 5_000).catch(String)),
        );
        throw new Error(
          `${String(error)}\n${JSON.stringify({ states, locks, failures: scope.failures }, null, 2)}`,
        );
      }
      const rows = await within(
        Promise.all(
          tabs.map((tab) =>
            tab.evaluate(async (channel) => {
              const { client } = globalThis.__embeddedPageState;
              const read = (await client.query("documents:read", {})) as Array<{ title: string }>;
              return read.filter((row) => row.title.startsWith(`${channel}:`)).length;
            }, channel),
          ),
        ),
        "every tab's read after the reset",
      );
      const pendingAfter = await within(
        Promise.all(tabs.map((tab) => idMappings(tab))),
        "the id mappings after the reset",
      );
      const after = new Set<string>();
      for (const [index, tab] of tabs.entries()) {
        await within(write(tab, `after-${index}`, after), "a write after the reset");
      }
      await waitForPageBodies(tabs, after);
      const stateErrors = (
        await Promise.all(
          tabs.map((tab) => tab.evaluate(() => globalThis.__embeddedPageState.errors)),
        )
      )
        .flat()
        .filter((error) => error !== "observed empty query result after data had existed");
      return {
        failures: [...scope.failures, ...stateErrors],
        leaders: (await Promise.all(tabs.map((tab) => lockReport(tab)))).filter((report) =>
          report.held.includes(report.me),
        ).length,
        pendingAfter,
        pendingBefore,
        rows,
      };
    } finally {
      await close(scope);
    }
  },

  /** Two tabs open at once: one leads, the other follows, and writes cross both ways. */
  embeddedSimultaneousOpen: async (commandContext: unknown, channel: string) => {
    const scope = open(commandContext);
    const [a, b] = await pages(scope, 2);
    try {
      await Promise.all([install(scope, a, channel), install(scope, b, channel)]);
      const reports = await Promise.all([lockReport(a), lockReport(b)]);
      const leaders = reports.filter((report) => report.held.includes(report.me));
      const [leader, follower] =
        leaders.length === 1 && reports[0] === leaders[0] ? [a, b] : [b, a];
      const expected = new Set<string>();
      await write(follower, "from-follower", expected);
      await write(leader, "from-leader", expected);
      await waitForPageBodies([a, b], expected);
      return {
        held: reports.map((report) => report.held),
        leaders: leaders.length,
        pending: reports.map((report) => report.pending),
        failures: [...scope.failures, ...(await pageErrors(scope.pages))],
      };
    } finally {
      await close(scope);
    }
  },

  /** The leader closes while the follower's writes are in flight: each write lands exactly once. */
  embeddedLeaderClosedMidMutation: async (commandContext: unknown, channel: string) => {
    const scope = open(commandContext);
    const [a, b] = await pages(scope, 2);
    try {
      await install(scope, a, channel);
      await install(scope, b, channel);
      const [leader, follower] = await roles(a, b);
      const burst = 24;
      await follower.evaluate((count) => {
        const state = globalThis.__embeddedPageState;
        const settled: Array<{ error?: string; ok: boolean }> = [];
        const spans: Array<{ name: string; end?: number; error?: string }> = [];
        state.burst = { settled, spans, total: count };
        state.client.trace.subscribe((span) => spans.push(span));
        for (let index = 0; index < count; index += 1) {
          state.writeDocument(`burst-${index}`).then(
            () => settled.push({ ok: true }),
            (error: unknown) => settled.push({ error: String(error), ok: false }),
          );
        }
      }, burst);
      await leader.close();
      await follower.waitForFunction(
        () => {
          const { burst } = globalThis.__embeddedPageState;
          return burst !== undefined && burst.settled.length === burst.total;
        },
        undefined,
        { timeout: 60_000 },
      );
      const settled = await follower.evaluate(
        () => globalThis.__embeddedPageState.burst?.settled ?? [],
      );
      const report = await poll(
        async () => {
          const current = await lockReport(follower);
          return current.held.includes(current.me) ? current : undefined;
        },
        "the follower to own storage after the leader closed",
        async () => ({
          lock: await lockReport(follower),
          settled: await follower.evaluate(
            () => globalThis.__embeddedPageState.burst?.settled ?? [],
          ),
          errors: await follower.evaluate(() => globalThis.__embeddedPageState.errors),
          connection: await follower.evaluate(() =>
            globalThis.__embeddedPageState.client.connection.get(),
          ),
          spans: await follower.evaluate(
            () => globalThis.__embeddedPageState.burst?.spans.slice(-100) ?? [],
          ),
        }),
      );
      const slugs = await follower.evaluate(async (prefix) => {
        const rows = await globalThis.__embeddedPageState.client.query("documents:read", {
          limit: 64,
          prefix,
        });
        if (!Array.isArray(rows)) throw new Error("documents:read did not answer rows");
        return rows.map((row) => String(Reflect.get(Object(row), "slug")));
      }, `${channel}:burst-`);
      const expected = new Set<string>();
      await write(follower, "after-handover", expected);
      await waitForPageBodies([follower], expected);
      return {
        burst,
        counts: [...slugs].sort().map((slug) => [slug, slugs.filter((s) => s === slug).length]),
        pending: report.pending,
        rejected: settled.filter((entry) => !entry.ok).map((entry) => entry.error ?? ""),
        settled: settled.length,
      };
    } finally {
      await close(scope);
    }
  },

  /** The leader goes into the back/forward cache and comes back a follower of its successor. */
  embeddedLeaderCached: async (commandContext: unknown, channel: string) => {
    const scope = open(commandContext);
    const [a, b] = await pages(scope, 2);
    try {
      await install(scope, a, channel);
      await install(scope, b, channel);
      const [leader, follower] = await roles(a, b);
      const expected = new Set<string>();
      await write(leader, "before-cache", expected);
      await waitForPageBodies([leader, follower], expected);

      await leader.evaluate(() => globalThis.dispatchEvent(new Event("pagehide")));
      const handover = await poll(async () => {
        const current = await lockReport(follower);
        return current.held.includes(current.me) ? current : undefined;
      }, "the follower to own storage while the leader is cached");
      const suspended = await leader.evaluate(async () => {
        try {
          await globalThis.__embeddedPageState.client.query("documents:read", {});
          return undefined;
        } catch (error) {
          return String(error);
        }
      });
      await write(follower, "while-cached", expected);

      await leader.evaluate(() => globalThis.dispatchEvent(new Event("pageshow")));
      await write(leader, "after-restore", expected);
      await write(follower, "after-restore-follower", expected);
      await waitForPageBodies([leader, follower], expected);
      const restored = await lockReport(leader);
      const local = await leader.evaluate(
        () => globalThis.__embeddedPageState.client.connection.get().local.status,
      );
      return {
        failures: [...scope.failures, ...(await pageErrors(scope.pages))],
        handover: { held: handover.held.length, pending: handover.pending },
        local,
        restored: {
          leads: restored.held.includes(restored.me),
          held: restored.held.length,
          pending: restored.pending,
        },
        suspended,
      };
    } finally {
      await close(scope);
    }
  },

  /** The worker dies during store setup: the open fails, nothing hangs, the store reopens. */
  embeddedWorkerCrashDuringSetup: async (commandContext: unknown, channel: string) => {
    const scope = open(commandContext);
    const [seed, crashed, reopened] = await pages(scope, 3);
    try {
      await install(scope, seed, channel);
      const expected = new Set<string>();
      await write(seed, "seeded", expected);
      await waitForPageBodies([seed], expected);
      await seed.evaluate(() => globalThis.__embeddedPageState.client.close());
      await seed.close();

      await crashed.goto(scope.pageUrl);
      const crash = await crashed.evaluate(
        async ({ browserUrl, storageId }) => {
          localStorage.setItem("convex-embedded.storageId", storageId);
          const Native = globalThis.Worker;
          let milestones = 0;
          // The third `starting` frame the worker posts is `store-open`, the setup's own start.
          globalThis.Worker = class extends Native {
            constructor(url: string | URL, options?: WorkerOptions) {
              super(url, options);
              if (options?.name !== "convex-embedded") return;
              this.addEventListener("message", (event) => {
                const frame: unknown = Reflect.get(Object(event.data), "frame");
                if (Reflect.get(Object(frame), "local")?.status !== "starting") return;
                milestones += 1;
                if (milestones !== 3) return;
                this.terminate();
                this.dispatchEvent(
                  new ErrorEvent("error", { message: "embedded worker crashed during setup" }),
                );
              });
            }
          };
          const { ConvexEmbeddedClient } = await import(browserUrl);
          const client = new ConvexEmbeddedClient();
          let openError: string | undefined;
          try {
            await client.open();
          } catch (error) {
            openError = String(error);
          }
          let queryError: string | undefined;
          try {
            await client.query("documents:read", {});
          } catch (error) {
            queryError = String(error);
          }
          const connection = client.connection.get();
          await client.close();
          return { connection, milestones, openError, queryError };
        },
        { browserUrl: scope.browserUrl, storageId: storageId(channel) },
      );

      await install(scope, reopened, channel);
      await waitForPageBodies([reopened], expected);
      const report = await lockReport(reopened);
      return { crash, reopened: { leads: report.held.includes(report.me) } };
    } finally {
      await close(scope);
    }
  },

  /** A third tab with another remote configuration is refused and leaves the first two alone. */
  embeddedRemoteConfigMismatch: async (commandContext: unknown, channel: string) => {
    const scope = open(commandContext);
    const [a, b, c] = await pages(scope, 3);
    const first = "http://127.0.0.1:3214";
    const second = "http://127.0.0.1:3215";
    try {
      await install(scope, a, channel, first);
      await install(scope, b, channel, first);
      await c.goto(scope.pageUrl);
      const refused = await c.evaluate(
        async ({ browserUrl, storageId, url }) => {
          localStorage.setItem("convex-embedded.storageId", storageId);
          const { ConvexEmbeddedClient } = await import(browserUrl);
          const client = new ConvexEmbeddedClient({ url });
          try {
            await client.open();
            return undefined;
          } catch (error) {
            return { error: String(error), local: client.connection.get().local };
          } finally {
            await client.close();
          }
        },
        { browserUrl: scope.browserUrl, storageId: storageId(channel), url: second },
      );
      const expected = new Set<string>();
      await write(a, "after-refusal-a", expected);
      await write(b, "after-refusal-b", expected);
      await waitForPageBodies([a, b], expected);
      return { failures: [...scope.failures, ...(await pageErrors([a, b]))], refused };
    } finally {
      await close(scope);
    }
  },

  /** A follower closes while the leader hands over: the survivor leads and nothing waits. */
  embeddedFollowerClosedDuringHandover: async (commandContext: unknown, channel: string) => {
    const scope = open(commandContext);
    const [a, b, c] = await pages(scope, 3);
    try {
      await install(scope, a, channel);
      await install(scope, b, channel);
      await install(scope, c, channel);
      const [leader, ...followers] = await roles(a, b, c);
      const [survivor, closing] = followers;
      const expected = new Set<string>();
      await write(leader, "before-handover", expected);
      await waitForPageBodies([leader, survivor, closing], expected);
      await Promise.all([
        leader.close(),
        closing.evaluate(async () => {
          await globalThis.__embeddedPageState.client.close();
        }),
      ]);
      const report = await poll(async () => {
        const current = await lockReport(survivor);
        return current.held.includes(current.me) && current.pending === 0 ? current : undefined;
      }, "the surviving follower to own storage alone");
      await write(survivor, "after-handover", expected);
      await waitForPageBodies([survivor], expected);
      return {
        failures: [...scope.failures, ...(await pageErrors([survivor]))],
        held: report.held.length,
        pending: report.pending,
      };
    } finally {
      await close(scope);
    }
  },

  /** The page reloads while its runtime is still opening; the next open owns the store again. */
  embeddedReloadDuringOpen: async (commandContext: unknown, channel: string) => {
    const scope = open(commandContext);
    const [page] = await pages(scope, 1);
    try {
      await install(scope, page, channel);
      const expected = new Set<string>();
      await write(page, "seeded", expected);
      await waitForPageBodies([page], expected);
      const reloads = 3;
      for (let round = 0; round < reloads; round += 1) {
        await page.reload();
        await page.evaluate(
          async ({ browserUrl, storageId }) => {
            localStorage.setItem("convex-embedded.storageId", storageId);
            const { ConvexEmbeddedClient } = await import(browserUrl);
            void new ConvexEmbeddedClient().open().catch(() => undefined);
            await new Promise((resolve) => setTimeout(resolve, 20 * Math.random()));
          },
          { browserUrl: scope.browserUrl, storageId: storageId(channel) },
        );
        await page.reload();
        await install(scope, page, channel);
        await waitForPageBodies([page], expected);
      }
      const report = await lockReport(page);
      return {
        failures: [...scope.failures, ...(await pageErrors([page]))],
        leads: report.held.includes(report.me),
        pending: report.pending,
      };
    } finally {
      await close(scope);
    }
  },

  /** The leader's worker is killed under its page: followers must still reach a leader. */
  embeddedLeaderWorkerKilled: async (commandContext: unknown, channel: string) => {
    const scope = open(commandContext);
    const [leader, follower] = await pages(scope, 2);
    try {
      await leader.goto(scope.pageUrl);
      await leader.evaluate(() => {
        const Native = globalThis.Worker;
        globalThis.Worker = class extends Native {
          constructor(url: string | URL, options?: WorkerOptions) {
            super(url, options);
            if (options?.name === "convex-embedded") globalThis.__embeddedWorker = this;
          }
        };
      });
      await install(scope, leader, channel, undefined, { navigate: false });
      await install(scope, follower, channel);
      const before = await lockReport(leader);
      if (!before.held.includes(before.me)) throw new Error("the first page did not lead");
      const expected = new Set<string>();
      await write(follower, "before-kill", expected);
      await waitForPageBodies([leader, follower], expected);

      await leader.evaluate(() => globalThis.__embeddedWorker?.terminate());
      const outcome = await follower.evaluate(async () => {
        try {
          await globalThis.__embeddedPageState.writeDocument("after-kill");
          return { ok: true };
        } catch (error) {
          return { error: String(error), ok: false };
        }
      });
      const report = await lockReport(follower);
      return {
        held: report.held.length,
        leads: report.held.includes(report.me),
        outcome,
      };
    } finally {
      await close(scope);
    }
  },
};

function open(commandContext: unknown): Scope {
  const context = playwright(commandContext);
  return {
    browserUrl: `/@fs${browserDistPath}`,
    context,
    failures: [],
    pageUrl: new URL("/__convex_embedded_page", context.page.url()).toString(),
    pages: [],
  };
}

async function pages(scope: Scope, count: number): Promise<Page[]> {
  for (let index = 0; index < count; index += 1) {
    const page = await scope.context.context.newPage();
    observePageFailures(page, scope.failures);
    scope.pages.push(page);
  }
  return scope.pages;
}

function storageId(channel: string): string {
  return `browser-command-${channel}`;
}

function install(
  scope: Scope,
  page: Page,
  channel: string,
  url?: string,
  options: { navigate?: boolean } = {},
): Promise<void> {
  return installEmbeddedPage(page, scope.pageUrl, scope.browserUrl, channel, {
    navigate: options.navigate,
    url,
  });
}

async function close(scope: Scope): Promise<void> {
  await Promise.all(scope.pages.map((page) => page.close().catch(() => undefined)));
}

/** Ranks the pages leader first; every page must have opened on the same scope. */
async function roles(...candidates: Page[]): Promise<Page[]> {
  const reports = await Promise.all(candidates.map((page) => lockReport(page)));
  const leaders = candidates.filter((_page, index) => {
    const report = reports[index];
    return report !== undefined && report.held.includes(report.me);
  });
  if (leaders.length !== 1) throw new Error(`expected one leader, found ${leaders.length}`);
  const [leader] = leaders;
  if (leader === undefined) throw new Error("no leader");
  return [leader, ...candidates.filter((page) => page !== leader)];
}

async function write(page: Page, body: string, expected: Set<string>): Promise<void> {
  await page.evaluate(async (body) => {
    await globalThis.__embeddedPageState.writeDocument(body);
  }, body);
  expected.add(body);
}

/**
 * The document id mappings a tab's store holds: one per document insert the deployment has not
 * mapped yet. A document's write inserts other rows beside it (its likes and tags), which map
 * the same way; only the documents are counted.
 */
function idMappings(page: Page): Promise<number> {
  return page.evaluate(async () => {
    const internal: unknown = Reflect.get(
      globalThis.__embeddedPageState.client,
      Symbol.for("convex-embedded.handle"),
    );
    const store: unknown = Reflect.get(internal as object, "store");
    const rows = Reflect.get(store as object, "rows") as (
      table: string,
      cursor: string | null,
    ) => Promise<{ rows: unknown[] }>;
    return (await rows("_id_mappings", null)).rows.filter(
      (row) => Reflect.get(row as object, "table") === "documents",
    ).length;
  });
}

function lockReport(page: Page): Promise<LockReport> {
  return page.evaluate(async () => {
    const owner = /^convex-embedded:storage-owner:/;
    const probe = `probe:${Math.random().toString(36).slice(2)}`;
    return await navigator.locks.request(probe, async () => {
      const state = await navigator.locks.query();
      const held = state.held ?? [];
      return {
        held: held.filter((lock) => owner.test(lock.name ?? "")).map((lock) => lock.clientId ?? ""),
        me: held.find((lock) => lock.name === probe)?.clientId ?? "",
        pending: (state.pending ?? []).filter((lock) => owner.test(lock.name ?? "")).length,
      };
    });
  });
}

async function pageErrors(pages: Page[]): Promise<string[]> {
  const errors = await Promise.all(
    pages.map((page) =>
      page.isClosed()
        ? []
        : page.evaluate(() => globalThis.__embeddedPageState?.errors ?? []).catch(() => []),
    ),
  );
  return errors.flat();
}
