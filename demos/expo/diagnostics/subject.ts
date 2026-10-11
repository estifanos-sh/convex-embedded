import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/expo";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";
import { requireNativeModule } from "expo";

import type { Dataset } from "../../../packages/embedded/bench/linear/data";
import * as files from "../../../packages/embedded/bench/linear/local/files";
import * as functions from "../../../packages/embedded/bench/linear/local/linear";
import type { DeviceMemory, IoCount, Memory } from "../../../packages/embedded/bench/linear/probe";
import type { Fields, Subject } from "../../../packages/embedded/bench/linear/subject";

/** The Expo module's diagnostics, which the package's API does not expose. */
interface Diagnostics {
  memory(): DeviceMemory;
}

/**
 * The embedded store on the device, through the Expo client on the bench's own application, with
 * no deployment, so every write stays on the device: what the bench's embedded subjects run, and
 * the app's memory as the module reads it after each workload.
 */
export class DeviceSubject implements Subject, Fields {
  readonly name = "embedded";
  readonly fields: Fields = this;
  private readonly diagnostics = requireNativeModule<Diagnostics>("ConvexEmbeddedNative");
  private client: ConvexEmbeddedClient | undefined;
  private issueIds: GenericId<"issues">[] = [];
  private labelIds: GenericId<"labels">[] = [];

  constructor(private readonly path: string) {}

  async open(): Promise<void> {
    const client = new ConvexEmbeddedClient({ path: this.path });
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
  }

  async hydrate(): Promise<number> {
    const page = (await this.opened().query(functions.issuesPage, {
      cursor: null,
      numItems: 1000,
    })) as { page: unknown[] };
    return page.page.length;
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

  fileGet(id: GenericId<"_storage">, reads: number): Promise<unknown> {
    return this.opened().action(files.fileGet, { id, reads });
  }

  fileUrl(id: GenericId<"_storage">): Promise<unknown> {
    return this.opened().action(files.fileUrl, { id });
  }

  async close(): Promise<void> {
    await this.client?.close();
    this.client = undefined;
  }

  size(): Promise<number | undefined> {
    return Promise.resolve(undefined);
  }

  io(): Promise<IoCount | undefined> {
    return Promise.resolve(undefined);
  }

  memory(): Promise<Memory> {
    return Promise.resolve({ device: this.diagnostics.memory() });
  }

  async destroy(): Promise<void> {
    await this.close();
  }

  private opened(): ConvexEmbeddedClient {
    if (this.client === undefined) throw new Error("diagnostics subject is not open");
    return this.client;
  }
}
