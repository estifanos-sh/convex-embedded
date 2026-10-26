import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";
import type { FunctionReference } from "convex/server";
import type { Value } from "convex/values";

import type { handle as Handle } from "../../src/client/handle";
import type { Driver } from "./page";

declare global {
  /** The client an application's page publishes for its test lane (`demos/notes/web/src/probe.ts`). */
  var __convexEmbeddedDemoClient: ConvexEmbeddedClient | undefined;
}

/**
 * The tab driver over an application's own page, installed as a context's init script
 * (`BrowserReplica`, `app`): it runs before the page's scripts, so it sees the client the page
 * publishes the moment the page publishes it, and reports that client's states and answers as the
 * bench's page reports its own. The application opens its client as it loads; `open` waits for
 * that open. Playwright sends this function's source alone, so it imports nothing at run time.
 */
export function adapt(): void {
  // `src/client/handle.ts` registers the same symbol, which every copy of the package names.
  const handle: typeof Handle = Symbol.for("convex-embedded.handle") as typeof Handle;
  const named = Symbol.for("functionName");
  let held: ConvexEmbeddedClient | undefined;
  let waiting: ((client: ConvexEmbeddedClient) => void)[] = [];
  const watches = new Map<number, () => void>();

  const described = (error: unknown): string => {
    const { code, name, message } = Object(error);
    return `${typeof code === "string" ? code : "untyped"} ${String(name)}: ${String(message)}`;
  };
  // Convex's own `makeFunctionReference` is this record; the page holds no copy of it to call.
  const reference = <Kind extends "query" | "mutation">(name: string) =>
    ({ [named]: name }) as unknown as FunctionReference<Kind>;
  const decoded = (text: string): Record<string, Value> => {
    const value: unknown = JSON.parse(text);
    if (typeof value !== "object" || value === null || Array.isArray(value))
      throw new Error("a function's arguments are an object");
    return Object.fromEntries(Object.entries(value));
  };
  const client = (): Promise<ConvexEmbeddedClient> =>
    held === undefined ? new Promise((resolve) => waiting.push(resolve)) : Promise.resolve(held);
  const opened = (): ConvexEmbeddedClient => {
    if (held === undefined) throw new Error("the page has published no client");
    return held;
  };

  Object.defineProperty(globalThis, "__convexEmbeddedDemoClient", {
    configurable: true,
    get: () => held,
    set(published: ConvexEmbeddedClient | undefined) {
      held = published;
      if (published === undefined) return;
      const connection = published[handle].connection;
      connection.subscribe((state) => void tabState(state));
      void tabState(connection.get());
      published.subscribeToConnectionState((state) => void tabConvex(state));
      void tabConvex(published.connectionState());
      globalThis.opening = published.open().then(() => undefined, described);
      for (const resolve of waiting) resolve(published);
      waiting = [];
    },
  });

  const driver: Driver = {
    async open() {
      await client();
      await globalThis.opening;
    },
    connection: () => opened().connectionState(),
    mutation: (name, args) => opened().mutation(reference<"mutation">(name), decoded(args)),
    query: (name, args) => opened().query(reference<"query">(name), decoded(args)),
    watch(id, name, args) {
      const watch = opened().watchQuery(reference<"query">(name), decoded(args));
      const answer = () => {
        let value: unknown;
        try {
          value = watch.localQueryResult();
        } catch (error) {
          void tabRefused(id, String(error).slice(0, 300));
          return;
        }
        if (value !== undefined) void tabAnswered(id, value);
      };
      watches.set(id, watch.onUpdate(answer));
      answer();
    },
    signIn: () => Promise.reject(new Error("the application signs in through its own page")),
    signOut() {
      throw new Error("the application signs out through its own page");
    },
    unwatch(id) {
      watches.get(id)?.();
      watches.delete(id);
    },
    async close() {
      for (const stop of watches.values()) stop();
      watches.clear();
      await held?.close();
    },
  };
  globalThis.tab = driver;
}
