import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/expo";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";
import { requireNativeModule } from "expo";

import { LinearApp } from "../../../packages/embedded/bench/linear/app";
import type { Batch, Dataset } from "../../../packages/embedded/bench/linear/data";
import * as files from "../../../packages/embedded/bench/linear/local/files";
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
  readonly certificate = {
    role: "product",
    thread: "worker",
    strict:
      "the client has no per-write persistence fence: a commit is synced only by a durable close",
    fence: "durable close (client.close)",
    rows: "Convex documents in the engine's binary codec, with the schema's indexes",
    build: "production",
  } as const;
  private client: ConvexEmbeddedClient | undefined;
  private readonly app = new LinearApp(() => {
    const client = this.opened();
    return {
      query: (reference, args) => client.query(reference as never, args as never),
      mutation: (reference, args) => client.mutation(reference as never, args as never),
    };
  });
  readonly decoder = this.app.decoder;

  constructor(private readonly path: string) {}

  async open(): Promise<void> {
    const client = new ConvexEmbeddedClient({ path: this.path });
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

  update(position: number, priority: number, updatedAt: number): Promise<void> {
    return this.app.update(position, priority, updatedAt);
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

  /** The client's only persistence fence is its durable close. */
  fence(): Promise<void> {
    return this.close();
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
