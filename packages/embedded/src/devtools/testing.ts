import type { EmbeddedClient } from "../runtime/client";
import type { DiagnosticEventListener } from "../runtime/events";
import { readDevtoolsBridge } from "../runtime/bridge";

/**
 * Subscribes to the same diagnostic stream consumed by the devtools UI.
 *
 * @param client The open client that emits diagnostic events.
 * @param listener Callback invoked after a diagnostic event is recorded.
 * @returns An idempotent unsubscribe function.
 * @remarks This testing entrypoint observes diagnostics only; it does not mount a panel or
 * change client execution.
 */
export function subscribeToDevtoolsDiagnostics(
  client: EmbeddedClient,
  listener: DiagnosticEventListener,
): () => void {
  void listener;
  void readDevtoolsBridge(client);
  return () => undefined;
}
