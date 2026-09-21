/// <reference lib="dom" />

import type { TanStackDevtoolsPlugin, TanStackDevtoolsPluginProps } from "@tanstack/devtools";
import { closeAll } from "./close";
import { DevtoolsSource, type DevtoolsClient } from "./core/source";
import type { Frame } from "./ui/tab";

/** Loads the app class lazily, so the shell stays light until the panel is first shown. */
export type AppLoader = () => Promise<new (source: DevtoolsSource) => Frame>;

interface Shown {
  kind: "shown";
  host: HTMLElement;
  source: DevtoolsSource;
  app: Frame | undefined;
}

type PanelState = { kind: "hidden" } | Shown | { kind: "closed" };

/** The TanStack plugin over one client. The source lives only while the panel is shown. */
export class Panel {
  private state: PanelState = { kind: "hidden" };
  readonly plugin: TanStackDevtoolsPlugin = {
    id: "convex-embedded",
    name: "Convex Embedded",
    render: (host, props) => this.render(host, props),
    destroy: () => this.hide(),
  };

  constructor(
    private readonly client: DevtoolsClient,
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

  /** A shown panel moving to a new host keeps its source and remounts only the app. */
  private show(host: HTMLElement): void {
    const previous = this.state.kind === "shown" ? this.state : undefined;
    const source = previous?.source ?? new DevtoolsSource(this.client);
    previous?.app?.close();
    const shown: Shown = { kind: "shown", host, source, app: undefined };
    this.state = shown;
    void this.load()
      .then((App) => {
        if (this.state !== shown) return;
        const app = new App(source);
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
    closeAll([() => previous.app?.close(), () => previous.source.close()]);
  }
}
