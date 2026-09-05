/// <reference lib="dom" />

import type { EmbeddedDevtoolsSource } from "./core/types";
import type { EmbeddedDevtoolsSinkOptions } from "./sink";

export type { EmbeddedDevtoolsSource } from "./core/types";

export interface MountEmbeddedDevtoolsOptions {
  defaultOpen?: boolean;
  position?: "bottom-left" | "bottom-right" | "top-left" | "top-right";
  sink?: EmbeddedDevtoolsSinkOptions | false;
  source?: EmbeddedDevtoolsSource;
  target?: HTMLElement;
}

export interface MountedEmbeddedDevtools {
  unmount(): void;
}
