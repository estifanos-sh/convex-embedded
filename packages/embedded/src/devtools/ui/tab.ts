/// <reference lib="dom" />

import type { EmbeddedDevtoolsView } from "../core/types";

/** A unit of the panel that renders into a host element it does not own. */
export interface Frame {
  open(host: HTMLElement): void;
  close(): void;
}

export interface Tab extends Frame {
  readonly id: EmbeddedDevtoolsView;
  readonly label: string;
}
