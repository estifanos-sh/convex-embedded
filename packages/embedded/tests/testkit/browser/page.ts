import "./globals";
const disallowedBrowserRuntimeError =
  /leader became unresponsive|worker request|timed out|document write failed/i;

export async function disposeBrowserPages(
  pages: readonly import("playwright").Page[],
  dispose: (page: import("playwright").Page) => Promise<unknown>,
): Promise<void> {
  await Promise.all(pages.map((page) => dispose(page).catch(() => undefined)));
  await Promise.all(pages.map((page) => page.close().catch(() => undefined)));
}

export interface EmbeddedPageState {
  /** Writes fired without awaiting, and how each one settled. */
  burst?: {
    settled: Array<{ error?: string; ok: boolean }>;
    spans: Array<{ name: string; end?: number; error?: string }>;
    total: number;
  };
  channel: string;
  client: {
    close(): Promise<void>;
    connection: { get(): { local: { status: string } } };
    doc: { write(table: string, id: string, fields: Record<string, unknown>): Promise<void> };
    mutation(name: string, args: Record<string, unknown>): Promise<unknown>;
    query(name: string, args: Record<string, unknown>): Promise<unknown>;
    reset(): Promise<void>;
    trace: {
      subscribe(
        listener: (span: { name: string; end?: number; error?: string }) => void,
      ): () => void;
    };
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
  options: {
    clearStorageId?: boolean;
    initialQuery?: boolean;
    /** `false` keeps the page where it is, with whatever the test installed on it first. */
    navigate?: boolean;
    url?: string;
  } = {},
): Promise<void> {
  if (options.navigate !== false) await page.goto(url);
  if (options.clearStorageId) {
    await page.evaluate(() => localStorage.removeItem("convex-embedded.storageId"));
  }
  await page.evaluate(
    async ({ browserUrl, channel, initialQuery, remoteUrl, storageId }) => {
      if (storageId) localStorage.setItem("convex-embedded.storageId", storageId);
      globalThis.__CONVEX_EMBEDDED_DEBUG_LOG__ = (event) => {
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
      const client = new ConvexEmbeddedClient(remoteUrl === undefined ? {} : { url: remoteUrl });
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
      const watch = client.watch("documents:read", {});
      watch.onUpdate(
        () => {
          pushRows((watch.localQueryResult() ?? []) as Array<{ title: string }>);
        },
        (error: unknown) => errors.push(formatError(error)),
      );
      globalThis.__embeddedPageState = {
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
      remoteUrl: options.url,
      storageId: `browser-command-${channel}`,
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
    const state = globalThis.__embeddedPageState;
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
          const state = globalThis.__embeddedPageState;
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
          const state = globalThis.__embeddedPageState;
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
