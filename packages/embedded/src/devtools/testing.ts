import type { EmbeddedClient } from "../runtime/client";
import type { DiagnosticEventListener } from "../runtime/events";
import { readDevtoolsBridge } from "../runtime/bridge";

export function subscribeToDevtoolsDiagnostics(
  client: EmbeddedClient,
  listener: DiagnosticEventListener,
): () => void {
  return readDevtoolsBridge(client).subscribe(listener);
}
