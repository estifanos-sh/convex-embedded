/// <reference lib="dom" />

import type { EmbeddedDevtoolsSource } from "./core/types";
import type { EmbeddedDevtoolsSinkOptions } from "./sink";

export type {
  EmbeddedDevtoolsPerformance,
  EmbeddedDevtoolsPerformanceBucket,
  EmbeddedDevtoolsSource,
} from "./core/types";

/**
 * Options for mounting the browser-only embedded devtools panel.
 *
 * @remarks Supply a source to share lifecycle ownership with another devtools consumer; otherwise
 * {@link mountEmbeddedDevtools} creates and disposes one.
 */
export interface MountEmbeddedDevtoolsOptions {
  /** Whether the panel opens immediately. @defaultValue `false` */
  defaultOpen?: boolean;
  /** Corner in which the panel is initially anchored. @defaultValue `"bottom-right"` */
  position?: "bottom-left" | "bottom-right" | "top-left" | "top-right";
  /** Diagnostic forwarding configuration, or `false` to disable forwarding. */
  sink?: EmbeddedDevtoolsSinkOptions | false;
  /** Existing source to render. The caller remains responsible for disposing it. */
  source?: EmbeddedDevtoolsSource;
  /** DOM node that receives the devtools host. @defaultValue `document.body` */
  target?: HTMLElement;
}

/**
 * A mounted devtools panel.
 *
 * @remarks Call {@link MountedEmbeddedDevtools.unmount} before its target is removed.
 */
export interface MountedEmbeddedDevtools {
  /** Removes the panel and stops resources created by `mountEmbeddedDevtools`. */
  unmount(): void;
}
