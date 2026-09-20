import type { TanStackDevtoolsPlugin, TanStackDevtoolsPluginProps } from "@tanstack/devtools";
import type { EmbeddedDevtoolsSource } from "./core/types";

export interface EmbeddedDevtoolsPanelDependencies {
  createSource(): EmbeddedDevtoolsSource;
  loadApp(): Promise<(host: HTMLElement, source: EmbeddedDevtoolsSource) => () => void>;
}

/** The source lives only while the panel is open; closing it drops every subscription. */
export function createEmbeddedDevtoolsPanel(dependencies: EmbeddedDevtoolsPanelDependencies): {
  plugin: TanStackDevtoolsPlugin;
  dispose(): void;
} {
  let source: EmbeddedDevtoolsSource | undefined;
  let appCleanup: (() => void) | undefined;
  let pendingMountToken: number | undefined;
  let currentHost: HTMLElement | undefined;
  let token = 0;
  let disposed = false;

  const close = (): void => {
    token += 1;
    pendingMountToken = undefined;
    const cleanup = appCleanup;
    appCleanup = undefined;
    const owned = source;
    source = undefined;
    currentHost = undefined;
    let failure: unknown;
    let failed = false;
    try {
      cleanup?.();
    } catch (error) {
      failure = error;
      failed = true;
    }
    try {
      owned?.dispose();
    } catch (error) {
      if (!failed) {
        failure = error;
        failed = true;
      }
    }
    if (failed) throw failure;
  };

  const render = (host: HTMLElement, props: TanStackDevtoolsPluginProps): void => {
    if (disposed) return;
    if (!props.devtoolsOpen) {
      close();
      return;
    }
    if (currentHost !== host) {
      currentHost = host;
      token += 1;
      appCleanup?.();
      appCleanup = undefined;
    }
    source ??= dependencies.createSource();
    if (appCleanup !== undefined) return;
    if (pendingMountToken === token) return;

    const mountToken = token;
    const panelSource = source;
    pendingMountToken = mountToken;
    void dependencies
      .loadApp()
      .then((mount) => {
        if (disposed || mountToken !== token || source !== panelSource || currentHost !== host)
          return;
        appCleanup = mount(host, panelSource);
      })
      .catch(() => undefined)
      .finally(() => {
        if (pendingMountToken === mountToken) pendingMountToken = undefined;
      });
  };

  return {
    plugin: {
      id: "convex-embedded",
      name: "Convex Embedded",
      render,
      destroy: close,
    },
    dispose(): void {
      if (disposed) return;
      disposed = true;
      close();
    },
  };
}
