import { mkdir, readdir, readFile, rm, stat, writeFile } from "node:fs/promises";
import { basename, dirname, join } from "node:path";

import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";
import { embeddedManifest, embeddedSchema, localModules, modules } from "virtual:convex-embedded";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
import { NativeHost } from "../../src/node/host";
import { WsDialer } from "../../src/node/socket";
import { NodeTransfer } from "../../src/node/transfer";
import { ProcessClient } from "../../src/runtime/process";
import { NativeStore } from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import type { HeapCounter } from "./counter";
import { LinearApp, type Ids } from "./app";
import type { Batch, Dataset } from "./data";
import { Footprint } from "./footprint";
import * as files from "./local/files";
import type { IoCount, Memory } from "./probe";
import type { Durability, Fields, Subject } from "./subject";

/**
 * The embedded store in a Node process, through the addon an application loads: the client the
 * Node entry builds, over the module graph and stamped device-only modules the bundler generates,
 * which this build carries the way an application's own build would.
 */
export class NativeSubject implements Subject, Fields {
  readonly name: string;
  private readonly artifact = NativeHost.artifact();
  readonly certificate = {
    role: "product",
    thread: "worker",
    strict: null,
    fence: "client.flush() after each write; grouped: one client.flush()",
    rows: "Convex documents in the engine's binary codec, with the schema's indexes",
    build: "production",
  } as const;
  private client: ProcessClient | undefined;
  private durability: Durability = "grouped";
  private readonly app = new LinearApp(() => {
    const client = this.opened();
    return {
      query: (reference, args) => client.query(reference as never, args as never),
      mutation: (reference, args) => client.mutation(reference as never, args as never),
    };
  });
  readonly decoder = this.app.decoder;
  readonly fields: Fields = this;

  /**
   * `path` is the store's file; its engine keeps its other files beside it. With `counter`, the
   * addon counts its heap and the subject is `embedded-heap`.
   */
  constructor(
    private readonly path: string,
    private readonly counter?: HeapCounter,
  ) {
    this.name = counter === undefined ? "embedded" : "embedded-heap";
  }

  /** Where the ids the load minted are kept, for a later process that runs one workload. */
  private get ids(): string {
    return join(dirname(this.path), `ids-${basename(this.path)}.json`);
  }

  /** Keeps the ids the load minted, so a workload in another process finds its rows. */
  async save(): Promise<void> {
    await writeFile(this.ids, JSON.stringify(this.app.minted));
  }

  /** The ids an earlier process's load kept. */
  async restore(): Promise<void> {
    this.app.minted = JSON.parse(await readFile(this.ids, "utf8")) as Ids;
  }

  async open(durability: Durability = "grouped"): Promise<void> {
    this.durability = durability;
    await mkdir(dirname(this.path), { recursive: true });
    const { artifact, path } = this;
    const client = new ProcessClient({
      localModules,
      moduleGraphHash: embeddedIdentity.moduleGraphHash,
      store: {
        manifest: embeddedManifest,
        modules,
        schema: embeddedSchema.runtimeStoreSchema,
        delete: () => this.delete(),
        open: async () =>
          new Store(
            await NativeStore.open(
              artifact.module.Store,
              new NodeTransfer(),
              new WsDialer(),
              path,
              path,
              EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
            ),
          ),
      },
    });
    await client.open();
    this.client = client;
  }

  load(dataset: Dataset, batches: readonly Batch[]): Promise<void> {
    return this.app.load(dataset, batches);
  }

  hydrate(): Promise<unknown> {
    return this.app.hydrate();
  }

  list(team: string, state: string, limit: number): Promise<unknown> {
    return this.app.list(team, state, limit);
  }

  byLabel(label: number, limit: number): Promise<unknown> {
    return this.app.byLabel(label, limit);
  }

  get(position: number): Promise<unknown> {
    return this.app.get(position);
  }

  detail(position: number): Promise<unknown> {
    return this.app.detail(position);
  }

  assigned(assignee: string, limit: number): Promise<unknown> {
    return this.app.assigned(assignee, limit);
  }

  async update(position: number, priority: number, updatedAt: number): Promise<void> {
    await this.app.update(position, priority, updatedAt);
    if (this.durability === "strict") await this.opened().flush();
  }

  mutation(
    name: "notes:create" | "notes:type" | "notes:append" | "cards:seed",
    args: Record<string, string | number>,
  ): Promise<unknown> {
    return this.opened().mutation(makeFunctionReference<"mutation">(name), args);
  }

  query(name: "cards:page", args: Record<string, string | number>): Promise<unknown> {
    return this.opened().query(makeFunctionReference<"query">(name), args);
  }

  async fileStore(bytes: number): Promise<GenericId<"_storage">> {
    return (await this.opened().action(files.fileStore, { bytes })) as GenericId<"_storage">;
  }

  fileGet(id: GenericId<"_storage">, reads: number): Promise<unknown> {
    return this.opened().action(files.fileGet, { id, reads });
  }

  fileUrl(id: GenericId<"_storage">): Promise<unknown> {
    return this.opened().action(files.fileUrl, { id });
  }

  fence(): Promise<void> {
    return this.opened().flush();
  }

  async close(): Promise<void> {
    await this.client?.close();
    this.client = undefined;
  }

  async size(): Promise<number> {
    let total = 0;
    for (const file of await this.files()) total += (await stat(file)).size;
    return total;
  }

  /** Counts no IO; starts the next workload's heap count, where the addon counts one. */
  io(): Promise<IoCount | undefined> {
    this.counter?.start();
    return Promise.resolve(undefined);
  }

  /**
   * The process's physical footprint, V8's heap and its RSS, and the addon's counted heap over
   * the workload where it counts one.
   */
  memory(): Promise<Memory> {
    return Promise.resolve({
      process: Footprint.read(),
      ...(this.counter === undefined ? {} : { heap: this.counter.read() }),
    });
  }

  async destroy(): Promise<void> {
    await this.close();
    await this.delete();
  }

  private async delete(): Promise<void> {
    await this.artifact.module.Store.delete?.(this.path);
    for (const file of await this.files()) await rm(file, { force: true });
    await rm(this.ids, { force: true });
  }

  /** The store's file and every file its engine keeps beside it. */
  private async files(): Promise<string[]> {
    const name = basename(this.path);
    const entries = await readdir(dirname(this.path)).catch(() => []);
    return entries
      .filter((entry) => entry.startsWith(name))
      .map((entry) => join(dirname(this.path), entry));
  }

  private opened(): ProcessClient {
    if (this.client === undefined) throw new Error("embedded subject is not open");
    return this.client;
  }
}
