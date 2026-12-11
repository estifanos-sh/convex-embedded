/// <reference lib="dom" />

import { TanStackDevtoolsCore } from "@tanstack/devtools";
import { Panel } from "./devtools/panel";
import type { EmbeddedClient } from "./client/client";
import type { Devtools } from "../../../docs/spec/runtime/entries.yaml";
import type { Panel as Shown } from "../../../docs/spec/runtime/client.yaml";

/** {@link Devtools} */
export interface EmbeddedDevtoolsOptions {
  /** {@link Devtools} */
  defaultOpen?: boolean;
  /** {@link Devtools} */
  position?: "bottom-left" | "bottom-right" | "top-left" | "top-right";
  /** {@link Devtools} */
  target?: HTMLElement;
}

/** {@link Devtools} {@link Shown} */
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

  /** {@link Devtools} */
  static open(client: EmbeddedClient, options: EmbeddedDevtoolsOptions = {}): EmbeddedDevtools {
    const devtools = new EmbeddedDevtools(client, options);
    (options.target ?? document.body).append(devtools.host);
    devtools.shell.mount(devtools.host);
    return devtools;
  }

  /** {@link Devtools} */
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
