import { describe, expect, test, vi } from "vitest";

import {
  createEmbeddedDevtoolsPanel,
  type EmbeddedDevtoolsPanelDependencies,
} from "../../src/devtools/mount";
import type { EmbeddedDevtoolsSource } from "../../src/devtools/core/types";
import type { TanStackDevtoolsPluginProps } from "@tanstack/devtools";

function props(devtoolsOpen: boolean): TanStackDevtoolsPluginProps {
  return { devtoolsOpen } as TanStackDevtoolsPluginProps;
}

function source(dispose: () => void): EmbeddedDevtoolsSource {
  return { dispose } as EmbeddedDevtoolsSource;
}

type MountApp = (host: HTMLElement, source: EmbeddedDevtoolsSource) => () => void;

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((next) => {
    resolve = next;
  });
  return { promise, resolve };
}

describe("embedded devtools panel resources", () => {
  test("creates resources only while open, tears them down, and reopens cleanly", async () => {
    const sourceDisposals: Array<ReturnType<typeof vi.fn>> = [];
    const loads = [deferred<MountApp>()];
    const appCleanups: Array<ReturnType<typeof vi.fn>> = [];
    const mountApp = vi.fn(() => {
      const cleanup = vi.fn();
      appCleanups.push(cleanup);
      return cleanup;
    });
    const createSource = vi.fn(() => {
      const dispose = vi.fn();
      sourceDisposals.push(dispose);
      return source(dispose);
    });
    const loadApp = vi.fn(() => loads.at(-1)!.promise);
    const dependencies: EmbeddedDevtoolsPanelDependencies = {
      createSource,
      loadApp,
    };
    const panel = createEmbeddedDevtoolsPanel(dependencies);
    const host = {} as HTMLDivElement;

    panel.plugin.render(host, props(false));
    expect(createSource).not.toHaveBeenCalled();

    panel.plugin.render(host, props(true));
    expect(createSource).toHaveBeenCalledTimes(1);
    expect(loadApp).toHaveBeenCalledTimes(1);

    panel.plugin.render(host, props(false));
    expect(sourceDisposals[0]).toHaveBeenCalledTimes(1);
    loads[0]!.resolve(mountApp);
    await Promise.resolve();
    expect(mountApp).not.toHaveBeenCalled();

    loads.push(deferred<MountApp>());
    panel.plugin.render(host, props(true));
    expect(createSource).toHaveBeenCalledTimes(2);
    expect(loadApp).toHaveBeenCalledTimes(2);
    loads[1]!.resolve(mountApp);
    await Promise.resolve();
    expect(mountApp).toHaveBeenCalledTimes(1);

    panel.plugin.render(host, props(false));
    expect(appCleanups[0]).toHaveBeenCalledTimes(1);
    expect(sourceDisposals[1]).toHaveBeenCalledTimes(1);
    panel.dispose();
    panel.dispose();
    expect(sourceDisposals[1]).toHaveBeenCalledTimes(1);
  });

  test("cleans up a mounted app before moving it to a new host", async () => {
    const cleanups: Array<ReturnType<typeof vi.fn>> = [];
    const hosts: HTMLElement[] = [];
    const mountApp: MountApp = (host) => {
      hosts.push(host);
      const cleanup = vi.fn();
      cleanups.push(cleanup);
      return cleanup;
    };
    const panel = createEmbeddedDevtoolsPanel({
      createSource: () => source(vi.fn()),
      loadApp: async () => mountApp,
    });
    const hostA = {} as HTMLDivElement;
    const hostB = {} as HTMLDivElement;

    panel.plugin.render(hostA, props(true));
    await Promise.resolve();
    panel.plugin.render(hostB, props(true));
    await Promise.resolve();

    expect(hosts).toEqual([hostA, hostB]);
    expect(cleanups[0]).toHaveBeenCalledTimes(1);
    panel.dispose();
    expect(cleanups[1]).toHaveBeenCalledTimes(1);
  });

  test("does not mount a pending app into a host replaced while open", async () => {
    const loads = [deferred<MountApp>(), deferred<MountApp>()];
    const mountApp = vi.fn<MountApp>();
    let loadCount = 0;
    const loadApp = vi.fn(() => loads[loadCount++]!.promise);
    const panel = createEmbeddedDevtoolsPanel({
      createSource: () => source(vi.fn()),
      loadApp,
    });
    const hostA = {} as HTMLDivElement;
    const hostB = {} as HTMLDivElement;

    panel.plugin.render(hostA, props(true));
    panel.plugin.render(hostB, props(true));
    loads[0]!.resolve(mountApp);
    await Promise.resolve();
    expect(mountApp).not.toHaveBeenCalled();
    loads[1]!.resolve(mountApp);
    await Promise.resolve();

    expect(mountApp).toHaveBeenCalledTimes(1);
    expect(mountApp.mock.calls[0]![0]).toBe(hostB);
    panel.dispose();
  });

  test("attempts every owned cleanup when each cleanup can throw", async () => {
    const appError = new Error("app cleanup failed");
    const sourceError = new Error("source cleanup failed");
    const appCleanup = vi.fn(() => {
      throw appError;
    });
    const sourceDispose = vi.fn(() => {
      throw sourceError;
    });
    const panel = createEmbeddedDevtoolsPanel({
      createSource: () => source(sourceDispose),
      loadApp: async () => () => appCleanup,
    });

    panel.plugin.render({} as HTMLDivElement, props(true));
    await Promise.resolve();
    expect(() => panel.dispose()).toThrow(appError);
    expect(appCleanup).toHaveBeenCalledTimes(1);
    expect(sourceDispose).toHaveBeenCalledTimes(1);
    panel.dispose();
    expect(appCleanup).toHaveBeenCalledTimes(1);
    expect(sourceDispose).toHaveBeenCalledTimes(1);
  });

  test("does not mount asynchronously after unmount", async () => {
    const load = deferred<MountApp>();
    const mountApp = vi.fn<MountApp>();
    const panel = createEmbeddedDevtoolsPanel({
      createSource: () => source(vi.fn()),
      loadApp: () => load.promise,
    });

    panel.plugin.render({} as HTMLDivElement, props(true));
    panel.dispose();
    load.resolve(mountApp);
    await Promise.resolve();

    expect(mountApp).not.toHaveBeenCalled();
  });
});
