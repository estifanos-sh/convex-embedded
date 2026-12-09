/// <reference lib="dom" />

import { TanStackDevtoolsCore } from "@tanstack/devtools";
import { Panel } from "./devtools/panel";
import type { EmbeddedClient } from "./client/client";

/** Options for the browser-only embedded devtools panel. */
export interface EmbeddedDevtoolsOptions {
  /** Whether the panel opens immediately. @defaultValue `false` */
  defaultOpen?: boolean;
  /** Corner in which the panel is initially anchored. @defaultValue `"bottom-right"` */
  position?: "bottom-left" | "bottom-right" | "top-left" | "top-right";
  /** DOM node that receives the devtools host. @defaultValue `document.body` */
  target?: HTMLElement;
}

/**
 * The browser-only embedded devtools panel for an open client.
 *
 * @remarks Call {@link EmbeddedDevtools.close} before its target is removed.
 */
export class EmbeddedDevtools {
  private readonly panel: Panel;
  private readonly host = document.createElement("div");
  private readonly shell: TanStackDevtoolsCore;
  private state: { kind: "open" } | { kind: "closed" } = { kind: "open" };

  private constructor(client: EmbeddedClient, options: EmbeddedDevtoolsOptions) {
    this.panel = new Panel(client, () => import("./devtools/ui/app").then((ui) => ui.App));
    this.shell = new TanStackDevtoolsCore({
      config: {
        defaultOpen: options.defaultOpen ?? false,
        position: options.position ?? "bottom-right",
      },
      plugins: [this.panel.plugin],
    });
  }

  /**
   * Mounts the panel for an open client.
   *
   * @param client The open client whose trace and connection state the panel shows.
   * @param options Panel placement.
   * @returns The mounted panel; {@link EmbeddedDevtools.close} removes it and its subscriptions.
   * @throws When called outside a DOM-capable browser environment.
   */
  static open(client: EmbeddedClient, options: EmbeddedDevtoolsOptions = {}): EmbeddedDevtools {
    const devtools = new EmbeddedDevtools(client, options);
    (options.target ?? document.body).append(devtools.host);
    devtools.shell.mount(devtools.host);
    return devtools;
  }

  /** Removes the panel and stops what it opened. Idempotent. */
  close(): void {
    if (this.state.kind === "closed") return;
    this.state = { kind: "closed" };
    try {
      this.panel.close();
    } finally {
      this.unmount();
    }
  }

  private unmount(): void {
    try {
      this.shell.unmount();
    } catch (error) {
      if (!(error instanceof Error) || error.message !== "Devtools is not mounted") throw error;
    } finally {
      this.host.remove();
    }
  }

  async [Symbol.asyncDispose](): Promise<void> {
    this.close();
  }
}
