import type { EmbeddedClient } from "./client";
import type { RunnerDevtoolsRequest } from "./runner";

export type DevtoolsOperationKind = "query" | "mutation" | "action" | "upload";

export interface DevtoolsOperation {
  args: unknown;
  durationMs?: number;
  error?: string;
  id: number;
  kind: DevtoolsOperationKind;
  name: string;
  result?: unknown;
  resultSize?: number;
  startedAt: number;
  status: "pending" | "success" | "error";
}

export interface DevtoolsQuery {
  args: unknown;
  error?: string;
  hasValue: boolean;
  key: string;
  name: string;
  subscribers: number;
  value?: unknown;
}

export interface DevtoolsUpload {
  contentType?: string;
  durationMs?: number;
  error?: string;
  size: number;
  startedAt: number;
  status: "pending" | "success" | "error";
  storageId?: string;
  url: string;
}

export interface DevtoolsClientSnapshot {
  runnerId: string;
  closed: boolean;
  operations: DevtoolsOperation[];
  queries: DevtoolsQuery[];
  uploads: DevtoolsUpload[];
}

export interface DevtoolsRunFunctionInput {
  args: Record<string, unknown>;
  kind: "query" | "mutation" | "action";
  path: string;
}

/** @internal */
export interface DevtoolsBridge {
  canResetLocalStore(): boolean;
  clearActivity(): void;
  resetLocalStore(): Promise<void>;
  runFunction(input: DevtoolsRunFunctionInput): Promise<unknown>;
  runtime(request: RunnerDevtoolsRequest): Promise<unknown>;
  snapshot(): DevtoolsClientSnapshot;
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
