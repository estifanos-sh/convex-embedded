/// <reference lib="dom" />

/** Options for mounting the browser-only embedded devtools panel. */
export interface MountEmbeddedDevtoolsOptions {
  /** Whether the panel opens immediately. @defaultValue `false` */
  defaultOpen?: boolean;
  /** Corner in which the panel is initially anchored. @defaultValue `"bottom-right"` */
  position?: "bottom-left" | "bottom-right" | "top-left" | "top-right";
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
