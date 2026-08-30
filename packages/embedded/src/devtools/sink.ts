/// <reference lib="dom" />

/**
 * Dev-server sink for the embedded diagnostic event stream.
 *
 * @packageDocumentation
 */
import { readDevtoolsBridge } from "../runtime/bridge";
import type { EmbeddedClient } from "../runtime/client";
import type { DiagnosticEvent } from "../runtime/events";

/** Dev-server path that collects forwarded diagnostic events. @public */
export const EMBEDDED_DEVTOOLS_SINK_PATH = "/__embedded/devtools";

const FLUSH_MS = 250;
const MAX_BATCH = 256;

/** Options for {@link startEmbeddedDevtoolsSink}. @public */
export interface EmbeddedDevtoolsSinkOptions {
  /** Endpoint that receives batched events. Defaults to {@link EMBEDDED_DEVTOOLS_SINK_PATH}. */
  endpoint?: string;
  /** Identifier distinguishing this page load in the log. Defaults to a random id. */
  session?: string;
}

/** Handle that stops forwarding. @public */
export interface StartedEmbeddedDevtoolsSink {
  /** Identifier this page load's events are tagged with. */
  readonly session: string;
  /** Stops forwarding and detaches the bridge listener. */
  stop(): void;
}

/**
 * Forwards diagnostic events to the dev server so they can be read outside the browser.
 *
 * @remarks
 * The panel renders the same stream in-page, which is unreadable from a terminal or another
 * machine. Forwarding lets a headless run or a remote session read the same events the panel
 * shows. Delivery is best-effort: a dev server without the collecting middleware disables the
 * sink after its first rejection rather than retrying every event.
 *
 * @param client - Embedded client whose bridge is forwarded.
 * @param options - Endpoint override.
 * @returns A handle that stops forwarding.
 * @public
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
    // Serializing and dispatching both raise synchronously, and neither is reachable by the
    // rejection handler below: a row holding an ordinary `v.int64()` throws out of
    // `JSON.stringify` on every batch, and a diagnostic stream that reports a fault by raising
    // one into the application has stopped being a diagnostic.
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
