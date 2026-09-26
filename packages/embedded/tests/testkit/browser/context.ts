import { getTimerTime } from "../../../src/lib/time.js";
import { at } from "../value.js";

/**
 * The playwright provider's `BrowserCommandContext` augmentation, stated locally. pnpm resolves
 * two peer variants of the test runner in this workspace, so the augmentation can land on the
 * other variant's interface; commands cast to this shape instead of depending on it.
 */
export interface PlaywrightCommandContext {
  context: import("playwright").BrowserContext;
  page: import("playwright").Page;
}

/** The Playwright context vitest hands a browser command, which its command API types as unknown. */
export function playwright(value: unknown): PlaywrightCommandContext {
  if (typeof at(value, "page") !== "object" || typeof at(value, "context") !== "object") {
    throw new Error("not a Playwright command context");
  }
  return value as PlaywrightCommandContext;
}

/**
 * A context whose pages open the real OPFS store, and whether this command owns it.
 *
 * Playwright's WebKit gives a context built with `browser.newContext()` no OPFS at all: every page
 * and worker in it rejects `navigator.storage.getDirectory()` with `UnknownError`, while the
 * provider's own context serves it. A page denied OPFS opens a private `:memory:` store and reports
 * `temporary-storage`, so pages that are supposed to share one durable store hold one each — and
 * the second page's promotion then tears the incumbent's runtime down with nothing to hand over,
 * which is not a handoff any of this can observe. The capability is probed rather than the engine
 * named, because either engine may move.
 */
export async function openDurableContext(
  command: PlaywrightCommandContext,
  pageUrl: string,
): Promise<{ context: import("playwright").BrowserContext; ownsContext: boolean }> {
  const browser = command.context.browser();
  if (!browser) return { context: command.context, ownsContext: false };
  const candidate = await browser.newContext();
  const probe = await candidate.newPage();
  let durable = false;
  try {
    await probe.goto(pageUrl);
    durable = await probe.evaluate(async () => {
      try {
        await navigator.storage.getDirectory();
        return true;
      } catch {
        return false;
      }
    });
  } catch {
    durable = false;
  }
  await probe.close().catch(() => undefined);
  if (durable) return { context: candidate, ownsContext: true };
  await candidate.close().catch(() => undefined);
  return { context: command.context, ownsContext: false };
}

export async function poll<T>(
  read: () => Promise<T | undefined>,
  label: string,
  diagnose?: () => Promise<unknown>,
): Promise<T> {
  const deadline = getTimerTime() + 30_000;
  while (getTimerTime() < deadline) {
    // A read that never settles (a page call into a runtime that stopped answering) ends the
    // wait at its deadline too, so the failure names this step rather than the test's timeout.
    const value = await settled(read(), deadline - getTimerTime());
    if (value !== undefined && value !== false) return value as T;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  const diagnosis = diagnose ? await settled(diagnose(), 5_000) : undefined;
  const diagnostic = diagnose
    ? `\n${JSON.stringify(diagnosis ?? "diagnosis did not settle", null, 2)}`
    : "";
  throw new Error(`Timed out waiting for ${label}.${diagnostic}`);
}

/** `step`'s value, or a failure naming `label` once `ms` pass without one. */
export async function within<T>(step: Promise<T>, label: string, ms = 30_000): Promise<T> {
  const value = await settled(
    step.then((result) => ({ result })),
    ms,
  );
  if (value === undefined) throw new Error(`Timed out waiting for ${label}.`);
  return value.result;
}

async function settled<T>(value: Promise<T>, ms: number): Promise<T | undefined> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      value,
      new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), Math.max(0, ms));
      }),
    ]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

export async function waitForRemoteInvalidation(
  page: import("playwright").Page,
  eventStart: number,
): Promise<void> {
  await page.waitForFunction(
    (start) => {
      const events = globalThis.__embeddedHostedState?.events;
      return events
        ?.slice(start)
        .some(
          (event) =>
            event.type === "remote" && (event.status === "starting" || event.status === "offline"),
        );
    },
    eventStart,
    { timeout: STATUS_HINT_DEADLINE_MS },
  );
}

export async function waitForRemoteStatus(
  page: import("playwright").Page,
  eventStart: number,
  status: string,
  timeout: number = STATUS_HINT_DEADLINE_MS,
): Promise<void> {
  await page.waitForFunction(
    ({ start, target }) => {
      const events = globalThis.__embeddedHostedState?.events;
      return events
        ?.slice(start)
        .some((event) => event.type === "remote" && event.status === target);
    },
    { start: eventStart, target: status },
    { timeout },
  );
}

export const STATUS_HINT_DEADLINE_MS = 1_500;
/** A socket reconnect and the tick that drains behind it are round trips, not local hints. */
export const REMOTE_STATE_DEADLINE_MS = 30_000;
