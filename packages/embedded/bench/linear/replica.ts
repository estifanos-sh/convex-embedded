import { mkdir, readdir, rm } from "node:fs/promises";
import { basename, dirname, join } from "node:path";

import type { FunctionReference } from "convex/server";
import type { Value } from "convex/values";
import { embeddedManifest, embeddedSchema, localModules, modules } from "virtual:convex-embedded";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
import { NativeHost } from "../../src/node/host";
import { NodeTransfer } from "../../src/node/transfer";
import { WsDialer } from "../../src/node/socket";
import type { Dialer } from "../../src/storage/socket";
import type { Transfer } from "../../src/storage/transfer";
import type { LocalFunctionReturns, PublicLocalAction } from "../../src/local/types";
import type { EmbeddedClient, LocalArgs, Watch } from "../../src/runtime/client";
import { ProcessClient } from "../../src/runtime/process";
import { handle } from "../../src/runtime/handle";
import { NativeStore } from "../../src/storage/native";
import type { Attributes, Span } from "../../src/runtime/trace";
import { Store } from "../../src/storage/store";

/** What a product check's device drives: its store on a host, replicating while online. */
export interface ReplicaPort {
  /** The latest refusal a watch answered. */
  readonly refused: string | undefined;
  /** Why the device is not replicating, read off its connection. */
  readonly fault: string | undefined;
  open(online: boolean): Promise<void>;
  close(): Promise<void>;
  destroy(): Promise<void>;
  mutation(reference: FunctionReference<"mutation">, args: Record<string, Value>): Promise<unknown>;
  query(reference: FunctionReference<"query">, args: Record<string, Value>): Promise<unknown>;
  until(
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    settled: (answer: unknown) => boolean,
  ): Promise<unknown>;
  watch(
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    answered: (answer: unknown) => void,
  ): () => void;
  ahead(places: readonly { table: string; id: string; field: string }[]): Promise<boolean>;
  idle(): Promise<void>;
  state(): unknown;
}

/**
 * A device the replication workloads measure: the embedded store in this Node process, on the
 * addon an application loads, replicating with the deployment at `url` while it is online and
 * running on what it holds while it is not.
 */
export class Replica implements ReplicaPort {
  private readonly artifact = NativeHost.artifact();
  private client: EmbeddedClient | undefined;
  /** The store the client opened, which `holds` reads directly. */
  private store: Store | undefined;

  /** `path` is the store's file; its engine keeps its other files beside it. */
  constructor(
    private readonly path: string,
    private readonly url: string,
    private readonly dialer: Dialer = new WsDialer(),
    private readonly transfer: Transfer = new NodeTransfer(),
  ) {}

  /** Opens the store, replicating when `online`. */
  async open(online: boolean): Promise<void> {
    await mkdir(dirname(this.path), { recursive: true });
    const { artifact, path } = this;
    const client = new ProcessClient({
      ...(online ? { hosted: { url: this.url } } : {}),
      localModules,
      moduleGraphHash: embeddedIdentity.moduleGraphHash,
      store: {
        manifest: embeddedManifest,
        modules,
        schema: embeddedSchema.runtimeStoreSchema,
        delete: () => this.delete(),
        open: async () => {
          this.store = new Store(
            await NativeStore.open(
              artifact.module.Store,
              this.transfer,
              this.dialer,
              path,
              path,
              EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
            ),
          );
          return this.store;
        },
      },
    });
    client.trace.subscribe((span) => this.count(span));
    await client.open();
    this.client = client;
  }

  /** Totals of the spans the client published, by `name` and `name.attribute`. */
  readonly split = new Map<string, number>();

  /** The latest refusal a watch answered, for a workload that reports why it stalled. */
  refused: string | undefined;

  /** Each `settled` event the client's ticks published, in order. */
  readonly settled: Attributes[] = [];

  private count(span: Span): void {
    if (span.end === undefined) return;
    for (const event of span.events)
      if (event.name === "settled" && event.attributes !== undefined)
        this.settled.push(event.attributes);
    const add = (key: string, value: number) =>
      this.split.set(key, (this.split.get(key) ?? 0) + value);
    add(`${span.name}.count`, 1);
    add(`${span.name}.ms`, span.end - span.start);
    for (const [key, value] of Object.entries(span.attributes))
      if (typeof value === "number") add(`${span.name}.${key}`, value);
  }

  mutation(
    reference: FunctionReference<"mutation">,
    args: Record<string, Value>,
  ): Promise<unknown> {
    return this.opened().mutation(reference, args);
  }

  /** Runs a device-only action of the bench's application. */
  action<Action extends PublicLocalAction>(
    reference: Action,
    ...args: LocalArgs<Action>
  ): LocalFunctionReturns<Action> {
    return this.opened().action(reference, ...args);
  }

  /** Runs `reference` on the device: from its store alone while it is offline. */
  query(reference: FunctionReference<"query">, args: Record<string, Value>): Promise<unknown> {
    return this.opened().query(reference, args);
  }

  /**
   * Watches `reference` until an answer satisfies `settled`, which it then returns: the device
   * holds what the query reads once it does.
   */
  until<T>(
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    settled: (answer: T) => boolean,
  ): Promise<T> {
    const watch = this.opened().watch(reference, args) as Watch<T>;
    return new Promise<T>((resolve) => {
      const check = () => {
        let answer: T | undefined;
        try {
          answer = watch.localQueryResult();
        } catch (error) {
          // A refused page is reported to its watch and asked again until it lands.
          this.refused = String(error).slice(0, 300);
          return false;
        }
        if (answer === undefined || !settled(answer)) return false;
        stop();
        resolve(answer);
        return true;
      };
      const stop = watch.onUpdate(() => void check());
      check();
    });
  }

  /** Calls `answered` with each answer of `reference` the device's watch gives; answers its stop. */
  watch<T>(
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    answered: (answer: T) => void,
  ): () => void {
    const watch = this.opened().watch(reference, args) as Watch<T>;
    const check = () => {
      let answer: T | undefined;
      try {
        answer = watch.localQueryResult();
      } catch (error) {
        this.refused = String(error).slice(0, 300);
        return;
      }
      if (answer !== undefined) answered(answer);
    };
    const stop = watch.onUpdate(check);
    check();
    return stop;
  }

  /**
   * Clears the store as the devtools panel does: the partition's rows go, and the store takes a
   * fresh replica, keeping the one it left for the deployment to retire.
   */
  clear(): Promise<void> {
    return this.opened()[handle].store.clear();
  }

  /**
   * Whether the store holds the row, read at once from its current state as devtools reads rows:
   * no query runs, so the read holds nothing and waits for nothing.
   */
  holds(table: string, id: string): boolean {
    if (this.store === undefined) throw new Error("replica is not open");
    return this.store.doc.read(table, [id])[0] !== undefined;
  }

  /** Whether any of `places` holds a record of this device the deployment has not placed back. */
  ahead(places: readonly { table: string; id: string; field: string }[]): Promise<boolean> {
    if (this.store === undefined) throw new Error("replica is not open");
    return this.store.field.ahead(places);
  }

  /** The client's connection state, for a workload that reports where it stalled. */
  state(): unknown {
    return this.opened().connection.get();
  }

  /**
   * Why the device is not replicating, read off its connection: the error its local runtime
   * failed with, or its replication blocked or ended with.
   */
  get fault(): string | undefined {
    if (this.client === undefined) return undefined;
    const { local, replication } = this.client.connection.get();
    const held = local.status === "failed" ? local : replication;
    return "error" in held ? `${held.error.code}: ${held.error.message}` : undefined;
  }

  /** Resolves once replication is online with nothing queued: every write has settled. */
  idle(): Promise<void> {
    return this.replication((state) => state.status === "online" && state.sync === "idle");
  }

  /** Resolves once the client's replication state satisfies `reached`. */
  replication(
    reached: (state: ReturnType<EmbeddedClient["connection"]["get"]>["replication"]) => boolean,
  ): Promise<void> {
    const client = this.opened();
    return new Promise<void>((resolve) => {
      const check = (state: ReturnType<EmbeddedClient["connection"]["get"]>) => {
        if (!reached(state.replication)) return;
        stop();
        resolve();
      };
      const stop = client.connection.subscribe(check);
      check(client.connection.get());
    });
  }

  async close(): Promise<void> {
    await this.client?.close();
    this.client = undefined;
    this.store = undefined;
  }

  async destroy(): Promise<void> {
    await this.close();
    await this.delete();
  }

  private async delete(): Promise<void> {
    await this.artifact.module.Store.delete?.(this.path);
    const name = basename(this.path);
    const entries = await readdir(dirname(this.path)).catch(() => []);
    for (const entry of entries.filter((held) => held.startsWith(name))) {
      await rm(join(dirname(this.path), entry), { force: true });
    }
  }

  private opened(): EmbeddedClient {
    if (this.client === undefined) throw new Error("replica is not open");
    return this.client;
  }
}
