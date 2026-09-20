import type { EmbeddedClient } from "./client";
import type { RunnerDevtoolsRequest } from "./runner";

export interface DevtoolsRunFunctionInput {
  args: Record<string, unknown>;
  kind: "query" | "mutation" | "action";
  path: string;
}

/** @internal */
export interface DevtoolsBridge {
  canResetLocalStore(): boolean;
  resetLocalStore(): Promise<void>;
  runFunction(input: DevtoolsRunFunctionInput): Promise<unknown>;
  runtime(request: RunnerDevtoolsRequest): Promise<unknown>;
}

const bridges = new WeakMap<EmbeddedClient, DevtoolsBridge>();

export function createDevtoolsBridge(client: EmbeddedClient, bridge: DevtoolsBridge): void {
  bridges.set(client, bridge);
}

export function readDevtoolsBridge(client: EmbeddedClient): DevtoolsBridge {
  const bridge = bridges.get(client);
  if (!bridge) throw new Error("This client does not expose an embedded devtools bridge.");
  return bridge;
}
