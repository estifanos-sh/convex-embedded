import type { TanStackDevtoolsPlugin, TanStackDevtoolsPluginProps } from "@tanstack/devtools";
import type { EmbeddedDevtoolsSource, MountEmbeddedDevtoolsOptions } from "./types";
import type { StartedEmbeddedDevtoolsSink } from "./sink";

export interface EmbeddedDevtoolsPanelDependencies {
  createSource(): EmbeddedDevtoolsSource;
  startSink(): StartedEmbeddedDevtoolsSink;
  loadApp(): Promise<(host: HTMLElement, source: EmbeddedDevtoolsSource) => () => void>;
}

export function createEmbeddedDevtoolsPanel(
  options: MountEmbeddedDevtoolsOptions,
  dependencies: EmbeddedDevtoolsPanelDependencies,
): { plugin: TanStackDevtoolsPlugin; dispose(): void } {
  const ownsSource = options.source === undefined;
  let source = options.source;
  let sink: StartedEmbeddedDevtoolsSink | undefined;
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
    const activeSink = sink;
    sink = undefined;
    const ownedSource = ownsSource ? source : undefined;
    if (ownsSource) source = undefined;
    currentHost = undefined;

    let firstError: unknown;
    let hasError = false;
    try {
      cleanup?.();
    } catch (error) {
      firstError = error;
      hasError = true;
    }
    try {
      activeSink?.stop();
    } catch (error) {
      if (!hasError) {
        firstError = error;
        hasError = true;
      }
    }
    try {
      ownedSource?.dispose();
    } catch (error) {
      if (!hasError) {
        firstError = error;
        hasError = true;
      }
    }
    if (hasError) throw firstError;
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
    if (source === undefined) source = dependencies.createSource();
    if (sink === undefined && options.sink !== false) sink = dependencies.startSink();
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
