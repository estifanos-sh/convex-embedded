import { getTimerTime } from "../../../src/lib/time.js";
import { devtoolsDistPath, devtoolsTestingDistPath } from "../../config/paths.js";
import type {
  BrowserLatencyBenchResult,
  BrowserLatencyBenchSample,
  BrowserLatencyBenchScenario,
  BrowserLatencyBenchSpan,
  BrowserScaleBenchSample,
  BrowserScalePageState,
} from "./types.js";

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
        at?: number;
        durationMs?: number;
        kind: string;
        name: string;
        phase: string;
        status: string;
        timing?: {
          argsEncodeMs: number;
          batchMs: number;
          beginMs: number;
          commitMs: number;
          handlerMs: number;
          notifyMs: number;
          prepareMs: number;
          resultEncodeMs: number;
          totalMs: number;
        };
      }> = [];
      const spans: BrowserLatencyBenchSpan[] = [];
      // page.evaluate serialises only this body, so a module-scope constant would not exist here.
      const maxSampleSpans = 32;
      // Below this count p99 is the maximum, so the gate would silently be a max check. Kept in
      // sync with the browser profile's iteration default.
      const minP99Samples = 100;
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
              at?: number;
              durationMs?: number;
              kind?: string;
              name?: string;
              phase?: string;
              status?: string;
              timing?: {
                argsEncodeMs: number;
                batchMs: number;
                beginMs: number;
                commitMs: number;
                handlerMs: number;
                notifyMs: number;
                prepareMs: number;
                resultEncodeMs: number;
                totalMs: number;
              };
              type?: string;
            };
            if (operation.type === "span") {
              spans.push({
                at: operation.at ?? 0,
                durationMs: operation.durationMs ?? 0,
                name: operation.name ?? "",
                phase: operation.phase ?? "",
                seenAt: performance.now(),
              });
              return;
            }
            if (operation.type === "operation") {
              operations.push({
                at: operation.at,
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
          p99: percentile(0.99),
        };
      };
      const timeMutation = async (
        operation: string,
        run: () => Promise<unknown>,
      ): Promise<BrowserLatencyBenchSample> => {
        const before = operations.length;
        const spanBefore = spans.length;
        const startedAt = performance.now();
        await run();
        const resolvedAt = performance.now();
        const measuredMs = resolvedAt - startedAt;
        const event = operations
          .slice(before)
          .find((entry) => entry.kind === "mutation" && entry.phase === "finish");
        const windowSpans = spans.slice(spanBefore).slice(0, maxSampleSpans);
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
          spans: windowSpans,
          timing: event.timing,
          totalRuntimeMs: event.timing.totalMs,
        };
      };
      const run = async (
        activeScenario: BrowserLatencyBenchScenario,
        iterations: number,
        warmups: number,
        latencyP99BudgetMs: number,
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
          argsEncodeMs: summarize(samples.map((sample) => sample.timing?.argsEncodeMs ?? 0)),
          batchMs: summarize(samples.map((sample) => sample.timing?.batchMs ?? 0)),
          beginMs: summarize(samples.map((sample) => sample.timing?.beginMs ?? 0)),
          commitMs: summarize(samples.map((sample) => sample.commitMs)),
          envelopeMs: summarize(samples.map((sample) => sample.envelopeMs)),
          handlerMs: summarize(samples.map((sample) => sample.timing?.handlerMs ?? 0)),
          measuredMs: summarize(samples.map((sample) => sample.measuredMs)),
          notifyMs: summarize(samples.map((sample) => sample.notifyMs)),
          outsideRuntimeMs: summarize(samples.map((sample) => sample.outsideRuntimeMs)),
          prepareMs: summarize(samples.map((sample) => sample.timing?.prepareMs ?? 0)),
          resultEncodeMs: summarize(samples.map((sample) => sample.timing?.resultEncodeMs ?? 0)),
          spanMs: summarize(
            samples.flatMap((sample) =>
              (sample.spans ?? [])
                .filter((span) => span.phase === "finish")
                .map((span) => span.durationMs),
            ),
          ),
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
        if (samples.length < minP99Samples) {
          suspicious.push(
            `measured p99 is only meaningful with at least ${minP99Samples} samples; this run had ${samples.length}`,
          );
        } else if (summaries.measuredMs.p99 > latencyP99BudgetMs) {
          suspicious.push(
            `measured p99 ${summaries.measuredMs.p99.toFixed(2)}ms exceeds browser latency budget ${latencyP99BudgetMs}ms`,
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
