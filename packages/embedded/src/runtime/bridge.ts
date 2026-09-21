import { makeFunctionReference } from "convex/server";
import type { EmbeddedClient } from "./client";
import type { RunnerDevtools } from "./devtools";
import type { Runner } from "./runner";

export interface DevtoolsRunFunctionInput {
  args: Record<string, unknown>;
  kind: "query" | "mutation" | "action";
  path: string;
}

/**
 * `client.devtools`: what the devtools panel drives on a client. Store inspection and edits go
 * to the runtime; a function runs through the client's own routing. @internal
 */
export class ClientDevtools {
  constructor(
    private readonly client: EmbeddedClient,
    private readonly runner: () => Promise<Runner>,
    private readonly reset: { available(): boolean; run(): Promise<void> },
  ) {}

  /** Whether the local store can be reset: only after the runtime failed to open. */
  get resettable(): boolean {
    return this.reset.available();
  }

  resetLocalStore(): Promise<void> {
    return this.reset.run();
  }

  run(input: DevtoolsRunFunctionInput): Promise<unknown> {
    const { client } = this;
    if (input.kind === "query") {
      return client.query(makeFunctionReference<"query">(input.path), input.args);
    }
    if (input.kind === "mutation") {
      return client.mutation(makeFunctionReference<"mutation">(input.path), input.args);
    }
    return client.action(makeFunctionReference<"action">(input.path), input.args);
  }

  snapshot = () => this.runtime((devtools) => devtools.snapshot());
  counts = (tables: string[]) => this.runtime((devtools) => devtools.counts(tables));
  rows = (table: string, cursor?: string | null, limit?: number) =>
    this.runtime((devtools) => devtools.rows(table, cursor, limit));
  patch = (table: string, id: string, fields: Record<string, unknown>) =>
    this.runtime((devtools) => devtools.patch(table, id, fields));
  remove = (table: string, id: string) => this.runtime((devtools) => devtools.remove(table, id));
  clear = () => this.runtime((devtools) => devtools.clear());

  private async runtime<T>(call: (devtools: RunnerDevtools) => Promise<T>): Promise<T> {
    return call((await this.runner()).devtools);
  }
}
