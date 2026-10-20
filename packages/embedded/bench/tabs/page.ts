import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";
import { makeFunctionReference } from "convex/server";
import { jsonToConvex, type Value } from "convex/values";

import type { EmbeddedConnectionState } from "../../src/runtime/connection";
import { handle } from "../../src/runtime/handle";

declare global {
  /** The tab's client, which a product check's device process drives (`bench/tabs/replica.ts`). */
  var tab: Tab;
  /** Each answer a watch of the tab gave, handed to the device process. */
  function tabAnswered(watch: number, answer: unknown): Promise<void>;
  /** A watch's answer that was a refusal. */
  function tabRefused(watch: number, error: string): Promise<void>;
  /** Each connection state the tab's client published. */
  function tabState(state: EmbeddedConnectionState): Promise<void>;
}

/**
 * One tab of a browser device: the bench's application through the package's browser client, as
 * an application's page holds it. Every tab of a device shares its origin's one store, led by one
 * tab's worker and followed by the others' (docs/laws/tabs.md).
 */
export class Tab {
  private client: ConvexEmbeddedClient | undefined;
  private readonly watches = new Map<number, () => void>();

  /** Opens the client, replicating with the deployment at `url` when one is given. */
  async open(url: string | null): Promise<void> {
    const client = new ConvexEmbeddedClient(url === null ? {} : { url });
    client[handle].connection.subscribe((state) => void tabState(state));
    void tabState(client[handle].connection.get());
    await client.open();
    this.client = client;
  }

  mutation(name: string, args: string): Promise<unknown> {
    return this.opened().mutation(makeFunctionReference<"mutation">(name), decodeArgs(args));
  }

  query(name: string, args: string): Promise<unknown> {
    return this.opened().query(makeFunctionReference<"query">(name), decodeArgs(args));
  }

  /** Hands each answer of `name` to the device process under `id` until `unwatch(id)`. */
  watch(id: number, name: string, args: string): void {
    const watch = this.opened().watchQuery(makeFunctionReference<"query">(name), decodeArgs(args));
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
    this.watches.set(id, watch.onUpdate(answer));
    answer();
  }

  unwatch(id: number): void {
    this.watches.get(id)?.();
    this.watches.delete(id);
  }

  async close(): Promise<void> {
    for (const stop of this.watches.values()) stop();
    this.watches.clear();
    await this.client?.close();
    this.client = undefined;
  }

  private opened(): ConvexEmbeddedClient {
    if (this.client === undefined) throw new Error("the tab's client is not open");
    return this.client;
  }
}

/** A function's arguments from Convex's JSON encoding, as the device process sends them. */
function decodeArgs(text: string): Record<string, Value> {
  const value = jsonToConvex(JSON.parse(text));
  if (
    typeof value !== "object" ||
    value === null ||
    Array.isArray(value) ||
    value instanceof ArrayBuffer
  )
    throw new Error("a function's arguments are an object");
  return Object.fromEntries(
    Object.entries(value).filter((entry): entry is [string, Value] => entry[1] !== undefined),
  );
}

globalThis.tab = new Tab();
