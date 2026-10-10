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
import { EmbeddedClient } from "../../src/runtime/client";
import { NativeStore } from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import type { HeapCounter } from "./counter";
import type { Dataset } from "./data";
import * as files from "./local/files";
import * as functions from "./local/linear";
import type { IoCount, Memory } from "./probe";
import type { Fields, Subject } from "./subject";

/**
 * The embedded store in a Node process, through the addon an application loads: the client the
 * Node entry builds, over the module graph and stamped device-only modules the bundler generates,
 * which this build carries the way an application's own build would.
 */
export class NativeSubject implements Subject, Fields {
  readonly name: string;
  private readonly artifact = NativeHost.artifact();
  private client: EmbeddedClient | undefined;
  private issueIds: GenericId<"issues">[] = [];
  private labelIds: GenericId<"labels">[] = [];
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
    await writeFile(this.ids, JSON.stringify({ issues: this.issueIds, labels: this.labelIds }));
  }

  /** The ids an earlier process's load kept. */
  async restore(): Promise<void> {
    const kept = JSON.parse(await readFile(this.ids, "utf8")) as {
      issues: GenericId<"issues">[];
      labels: GenericId<"labels">[];
    };
    this.issueIds = kept.issues;
    this.labelIds = kept.labels;
  }

  async open(): Promise<void> {
    await mkdir(dirname(this.path), { recursive: true });
    const { artifact, path } = this;
    const client = new EmbeddedClient({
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

  async load(dataset: Dataset, batch: number): Promise<void> {
    const client = this.opened();
    this.issueIds = [];
    for (let at = 0; at < dataset.issues.length; at += batch) {
      const ids = (await client.mutation(functions.insertIssues, {
        rows: dataset.issues.slice(at, at + batch),
      })) as GenericId<"issues">[];
      this.issueIds.push(...ids);
    }
    this.labelIds = (await client.mutation(functions.insertLabels, {
      rows: [...dataset.labels],
    })) as GenericId<"labels">[];
    const issues = this.issueIds;
    const labels = this.labelIds;
    for (let at = 0; at < dataset.issueLabels.length; at += batch) {
      const rows = dataset.issueLabels
        .slice(at, at + batch)
        .map((row) => ({ issue: issues[row.issue]!, label: labels[row.label]! }));
      await client.mutation(functions.insertIssueLabels, { rows });
    }
    for (let at = 0; at < dataset.comments.length; at += batch) {
      const rows = dataset.comments
        .slice(at, at + batch)
        .map((row) => ({ ...row, issue: issues[row.issue]! }));
      await client.mutation(functions.insertComments, { rows });
    }
  }

  async hydrate(): Promise<number> {
    const client = this.opened();
    let rows = 0;
    let cursor: string | null = null;
    for (;;) {
      const page = (await client.query(functions.issuesPage, { cursor, numItems: 1000 })) as {
        page: unknown[];
        isDone: boolean;
        continueCursor: string;
      };
      rows += page.page.length;
      if (page.isDone) return rows;
      cursor = page.continueCursor;
    }
  }

  async list(team: string, state: string, limit: number): Promise<number> {
    return ((await this.opened().query(functions.list, { team, state, limit })) as unknown[])
      .length;
  }

  async byLabel(label: number, limit: number): Promise<number> {
    const rows = await this.opened().query(functions.byLabel, {
      label: this.labelIds[label]!,
      limit,
    });
    return (rows as unknown[]).length;
  }

  async get(position: number): Promise<void> {
    await this.opened().query(functions.get, { id: this.issueIds[position]! });
  }

  async detail(position: number): Promise<void> {
    await this.opened().query(functions.detail, { id: this.issueIds[position]! });
  }

  async update(position: number, priority: number, updatedAt: number): Promise<void> {
    await this.opened().mutation(functions.update, {
      id: this.issueIds[position]!,
      priority,
      updatedAt,
    });
  }

  mutation(
    name: "notes:create" | "notes:type" | "notes:append",
    args: Record<string, string | number>,
  ): Promise<unknown> {
    return this.opened().mutation(makeFunctionReference<"mutation">(name), args);
  }

  async fileStore(bytes: number): Promise<GenericId<"_storage">> {
    return (await this.opened().action(files.fileStore, { bytes })) as GenericId<"_storage">;
  }

  fileGet(id: GenericId<"_storage">): Promise<unknown> {
    return this.opened().action(files.fileGet, { id });
  }

  fileUrl(id: GenericId<"_storage">): Promise<unknown> {
    return this.opened().action(files.fileUrl, { id });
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
   * The process's memory as Node reads it, `maxRSS` (kibibytes) its peak since it started, and
   * the addon's counted heap over the workload where it counts one.
   */
  memory(): Promise<Memory> {
    const { rss, external, arrayBuffers } = process.memoryUsage();
    const maxRss = process.resourceUsage().maxRSS * 1024;
    return Promise.resolve({
      process: { rss, external, arrayBuffers, maxRss },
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

  private opened(): EmbeddedClient {
    if (this.client === undefined) throw new Error("embedded subject is not open");
    return this.client;
  }
}
