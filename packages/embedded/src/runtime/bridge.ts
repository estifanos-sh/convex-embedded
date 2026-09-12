import { reportListenerError } from "../lib/error";
import type { EmbeddedClient } from "./client";
import type { DiagnosticEvent, DiagnosticEventListener, EmbeddedOperationKind } from "./events";
import type { RunMutationTiming, RunnerDevtoolsRequest } from "./runner";

export interface DevtoolsOperation {
  args: unknown;
  durationMs?: number;
  error?: string;
  id: number;
  kind: EmbeddedOperationKind;
  name: string;
  result?: unknown;
  resultSize?: number;
  startedAt: number;
  status: "pending" | "success" | "error";
  timing?: RunMutationTiming;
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

interface DevtoolsControls {
  canResetLocalStore(): boolean;
  clearActivity(): void;
  resetLocalStore(): Promise<void>;
  runFunction(input: DevtoolsRunFunctionInput): Promise<unknown>;
  runtime(request: RunnerDevtoolsRequest): Promise<unknown>;
  snapshot(): DevtoolsClientSnapshot;
}

/** @internal */
export interface DevtoolsBridge {
  canResetLocalStore(): boolean;
  clearActivity(): void;
  resetLocalStore(): Promise<void>;
  emit(event: DiagnosticEvent): void;
  hasListeners(): boolean;
  runFunction(input: DevtoolsRunFunctionInput): Promise<unknown>;
  runtime(request: RunnerDevtoolsRequest): Promise<unknown>;
  snapshot(): DevtoolsClientSnapshot;
  subscribe(listener: DiagnosticEventListener): () => void;
}

const bridges = new WeakMap<EmbeddedClient, DevtoolsBridge>();

export function createDevtoolsBridge(
  client: EmbeddedClient,
  controls: DevtoolsControls,
): DevtoolsBridge {
  const bridge = new ClientDevtoolsBridge(controls);
  bridges.set(client, bridge);
  return bridge;
}

export function readDevtoolsBridge(client: EmbeddedClient): DevtoolsBridge {
  const bridge = bridges.get(client);
  if (!bridge) throw new Error("This client does not expose an embedded devtools bridge.");
  return bridge;
}

class ClientDevtoolsBridge implements DevtoolsBridge {
  private readonly listeners = new Set<DiagnosticEventListener>();

  constructor(private readonly controls: DevtoolsControls) {}

  clearActivity(): void {
    this.controls.clearActivity();
  }

  canResetLocalStore(): boolean {
    return this.controls.canResetLocalStore();
  }

  resetLocalStore(): Promise<void> {
    return this.controls.resetLocalStore();
  }

  emit(event: DiagnosticEvent): void {
    for (const listener of Array.from(this.listeners)) {
      try {
        listener(event);
      } catch (error) {
        reportListenerError(error);
      }
    }
  }

  hasListeners(): boolean {
    return this.listeners.size > 0;
  }

  runFunction(input: DevtoolsRunFunctionInput): Promise<unknown> {
    return this.controls.runFunction(input);
  }

  runtime(request: RunnerDevtoolsRequest): Promise<unknown> {
    return this.controls.runtime(request);
  }

  snapshot(): DevtoolsClientSnapshot {
    return this.controls.snapshot();
  }

  subscribe(listener: DiagnosticEventListener): () => void {
    this.listeners.add(listener);
    let active = true;
    return () => {
      if (!active) return;
      active = false;
      this.listeners.delete(listener);
    };
  }
}
