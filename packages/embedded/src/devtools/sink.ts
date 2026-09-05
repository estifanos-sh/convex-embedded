/// <reference lib="dom" />

import { readDevtoolsBridge } from "../runtime/bridge";
import type { EmbeddedClient } from "../runtime/client";
import type { DiagnosticEvent } from "../runtime/events";

export const EMBEDDED_DEVTOOLS_SINK_PATH = "/__embedded/devtools";

const FLUSH_MS = 250;
const MAX_BATCH = 256;

export interface EmbeddedDevtoolsSinkOptions {
  endpoint?: string;
  session?: string;
}

export interface StartedEmbeddedDevtoolsSink {
  readonly session: string;
  stop(): void;
}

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

  const unsubscribe = readDevtoolsBridge(client).subscribe((event: DiagnosticEvent) => {
    if (stopped || unavailable) return;
    if (queue.length >= MAX_BATCH) queue.shift();
    queue.push(event);
    timer ??= setTimeout(flush, FLUSH_MS);
  });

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
