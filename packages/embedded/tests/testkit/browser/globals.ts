import type { Span } from "../../../src/runtime/trace";
import type { HostedDeviceState } from "./hostedPage";
import type { EmbeddedPageState } from "./page";

/**
 * What the page installers hang on the browser's global object. Code inside `page.evaluate`
 * runs serialized in the page and cannot import, so it reaches the state through `globalThis`.
 */
declare global {
  var __embeddedHostedState: HostedDeviceState;
  var __embeddedPageState: EmbeddedPageState;
  /** The runtime worker a test captured by wrapping `Worker` before the client opened. */
  var __embeddedWorker: Worker | undefined;
  /** The demo body controller's phase trace, when a test installs the sink before opening. */
  var __demoBodyTrace: Array<{ at: number; kind: string; phase?: string }> | undefined;
  /** The spans the demo's client closed, when a test subscribes to its trace. */
  var __demoSpans: Span[] | undefined;
  /** What the lanes read off the demo's memoized client, as `demos/browser/vite/src/probe.ts` hangs it. */
  var __convexEmbeddedDemoClient:
    | {
        connection: { get(): unknown; subscribe(listener: (state: unknown) => void): () => void };
        trace: { subscribe(listener: (span: Span) => void): () => void };
      }
    | undefined;
  var __CONVEX_EMBEDDED_DEBUG_LOG__:
    | ((event: { detail?: unknown; phase: string; source: "worker" }) => void)
    | undefined;
}
