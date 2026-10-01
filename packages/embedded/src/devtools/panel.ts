/// <reference lib="dom" />

import type { TanStackDevtoolsPlugin, TanStackDevtoolsPluginProps } from "@tanstack/devtools";
import type { EmbeddedClient } from "../runtime/client";
import type { handle } from "../runtime/handle";
import { Spans } from "./spans";
import type { Frame } from "./ui/app";

/** What the panel reads from a client: its trace, its connection cell, and the store window. */
export type PanelClient = Pick<EmbeddedClient, "trace" | "connection" | "devtools" | typeof handle>;

/** Loads the app class lazily, so the shell stays light until the panel is first shown. */
export type AppLoader = () => Promise<new (client: PanelClient, spans: Spans) => Frame>;

interface Shown {
  kind: "shown";
  host: HTMLElement;
  spans: Spans;
  app: Frame | undefined;
}

type PanelState = { kind: "hidden" } | Shown | { kind: "closed" };

/** The TanStack plugin over one client. Spans are retained only while the panel is shown. */
export class Panel {
  private state: PanelState = { kind: "hidden" };
  readonly plugin: TanStackDevtoolsPlugin = {
    id: "convex-embedded",
    name: "Convex Embedded",
    render: (host, props) => this.render(host, props),
    destroy: () => this.hide(),
  };

  constructor(
    private readonly client: PanelClient,
    private readonly load: AppLoader,
  ) {}

  close(): void {
    this.settle({ kind: "closed" });
  }

  private hide(): void {
    this.settle({ kind: "hidden" });
  }

  private render(host: HTMLElement, props: TanStackDevtoolsPluginProps): void {
    if (this.state.kind === "closed") return;
    if (!props.devtoolsOpen) return this.hide();
    if (this.state.kind === "shown" && this.state.host === host) return;
    this.show(host);
  }

  /** A shown panel moving to a new host keeps its spans and remounts only the app. */
  private show(host: HTMLElement): void {
    const previous = this.state.kind === "shown" ? this.state : undefined;
    const spans = previous?.spans ?? new Spans(this.client.trace);
    previous?.app?.close();
    const shown: Shown = { kind: "shown", host, spans, app: undefined };
    this.state = shown;
    void this.load()
      .then((App) => {
        if (this.state !== shown) return;
        const app = new App(this.client, spans);
        this.state = { ...shown, app };
        app.open(host);
      })
      .catch(() => undefined);
  }

  private settle(next: PanelState): void {
    const previous = this.state;
    if (previous.kind === "closed") return;
    this.state = next;
    if (previous.kind !== "shown") return;
    try {
      previous.app?.close();
    } finally {
      previous.spans.close();
    }
  }
}
