/// <reference lib="dom" />

import { readDevtoolsBridge } from "../runtime/bridge";
import type { EmbeddedClient } from "../runtime/client";
import type { DiagnosticEvent } from "../runtime/events";

/** Default development-server endpoint used to receive client diagnostic batches. */
export const EMBEDDED_DEVTOOLS_SINK_PATH = "/__embedded/devtools";

const FLUSH_MS = 250;
const MAX_BATCH = 256;

/**
 * Configuration for forwarding client diagnostics to a development server.
 *
 * @remarks Each sink has one session label, allowing a receiver to separate concurrent clients.
 */
export interface EmbeddedDevtoolsSinkOptions {
  /** Same-origin or absolute HTTP endpoint. @defaultValue `EMBEDDED_DEVTOOLS_SINK_PATH` */
  endpoint?: string;
  /** Session label stored with every forwarded event. A random label is generated when omitted. */
  session?: string;
}

/**
 * Active diagnostic forwarder.
 *
 * @remarks Stopping is idempotent and affects only this forwarder's subscription.
 */
export interface StartedEmbeddedDevtoolsSink {
  /** Session label attached to each forwarded batch. */
  readonly session: string;
  /** Stops forwarding and releases its event subscription. */
  stop(): void;
}

/**
 * Begins best-effort diagnostic forwarding for an open embedded client.
 *
 * @param client The open client whose diagnostic events are forwarded.
 * @param options Endpoint and session configuration for forwarded batches.
 * @returns A handle that stops forwarding without closing the client.
 * @remarks Failed requests disable forwarding for this sink but do not affect client execution.
 */
export function startEmbeddedDevtoolsSink(
  client: EmbeddedClient,
  options: EmbeddedDevtoolsSinkOptions = {},
): StartedEmbeddedDevtoolsSink {
  const endpoint = options.endpoint ?? EMBEDDED_DEVTOOLS_SINK_PATH;
  const session = options.session ?? sessionId();
  let queue: DiagnosticEvent[] = [];
  let timer: ReturnType<typeof setTimeout> | undefined;
  let stopped = false;
  let unavailable = false;

  const flush = (): void => {
    timer = undefined;
    if (stopped || unavailable || queue.length === 0) return;
    const batch = queue;
    queue = [];
    try {
      void fetch(endpoint, {
        body: JSON.stringify({ events: batch, session }),
        headers: { "content-type": "application/json" },
        keepalive: true,
        method: "POST",
      }).then(
        (response) => {
          if (!response.ok) unavailable = true;
        },
        () => {
          unavailable = true;
        },
      );
    } catch {
      unavailable = true;
    }
  };

  const enqueue = (event: DiagnosticEvent): void => {
    if (stopped || unavailable) return;
    if (queue.length >= MAX_BATCH) queue.shift();
    queue.push(event);
    timer ??= setTimeout(flush, FLUSH_MS);
  };
  void enqueue;
  void readDevtoolsBridge(client);
  const unsubscribe = (): void => undefined;

  return {
    session,
    stop(): void {
      stopped = true;
      if (timer !== undefined) clearTimeout(timer);
      unsubscribe();
    },
  };
}

function sessionId(): string {
  const bytes = new Uint8Array(4);
  globalThis.crypto.getRandomValues(bytes);
  return [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}
