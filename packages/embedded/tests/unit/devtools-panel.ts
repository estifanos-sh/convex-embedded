import type { TanStackDevtoolsPluginProps } from "@tanstack/devtools";
import { describe, expect, test, vi } from "vitest";

import type { DevtoolsSource } from "../../src/devtools/core/source";
import { Panel, type AppLoader } from "../../src/devtools/panel";
import type { Frame } from "../../src/devtools/ui/tab";
import { devtoolsClient, devtoolsRuntime } from "../testkit/devtools";

function props(devtoolsOpen: boolean): TanStackDevtoolsPluginProps {
  return { devtoolsOpen } as TanStackDevtoolsPluginProps;
}

type AppClass = new (source: DevtoolsSource) => Frame;

/** An app class whose every instance reports where it opened and whether it closed. */
function app(close: () => void = () => undefined) {
  const hosts: HTMLElement[] = [];
  const closes: Array<ReturnType<typeof vi.fn>> = [];
  const App: AppClass = class implements Frame {
    private readonly closed = vi.fn(close);
    constructor(_source: DevtoolsSource) {
      closes.push(this.closed);
    }
    open(host: HTMLElement): void {
      hosts.push(host);
    }
    close(): void {
      this.closed();
    }
  };
  return { App, closes, hosts };
}

function host(): HTMLDivElement {
  return {} as HTMLDivElement;
}

describe("the devtools panel", () => {
  test("opens a source only while shown, releases it on hide, and reopens cleanly", async () => {
    const client = devtoolsClient(devtoolsRuntime());
    const first = Promise.withResolvers<AppClass>();
    const second = Promise.withResolvers<AppClass>();
    const { App, closes, hosts } = app();
    let loads = 0;
    const load = vi.fn<AppLoader>(() => (loads++ === 0 ? first : second).promise);
    const panel = new Panel(client, load);
    const shell = host();

    panel.plugin.render(shell, props(false));
    expect(client.trace.observed).toBe(false);

    panel.plugin.render(shell, props(true));
    expect(client.trace.observed).toBe(true);
    expect(load).toHaveBeenCalledTimes(1);

    panel.plugin.render(shell, props(false));
    expect(client.trace.observed).toBe(false);
    first.resolve(App);
    await Promise.resolve();
    expect(hosts).toEqual([]);

    panel.plugin.render(shell, props(true));
    expect(client.trace.observed).toBe(true);
    expect(load).toHaveBeenCalledTimes(2);
    second.resolve(App);
    await Promise.resolve();
    expect(hosts).toEqual([shell]);

    panel.plugin.render(shell, props(false));
    expect(closes[0]).toHaveBeenCalledTimes(1);
    expect(client.trace.observed).toBe(false);
    panel.close();
    panel.close();
    expect(closes[0]).toHaveBeenCalledTimes(1);
  });

  test("closes a mounted app before moving it to a new host, keeping the source", async () => {
    const client = devtoolsClient(devtoolsRuntime());
    const { App, closes, hosts } = app();
    const panel = new Panel(client, async () => App);
    const hostA = host();
    const hostB = host();

    panel.plugin.render(hostA, props(true));
    await Promise.resolve();
    panel.plugin.render(hostB, props(true));
    await Promise.resolve();

    expect(hosts).toEqual([hostA, hostB]);
    expect(closes[0]).toHaveBeenCalledTimes(1);
    expect(client.devtools.snapshot).toHaveBeenCalledTimes(1);
    panel.close();
    expect(closes[1]).toHaveBeenCalledTimes(1);
  });

  test("does not open a pending app into a host replaced while shown", async () => {
    const client = devtoolsClient(devtoolsRuntime());
    const first = Promise.withResolvers<AppClass>();
    const second = Promise.withResolvers<AppClass>();
    const { App, hosts } = app();
    let loads = 0;
    const panel = new Panel(client, () => (loads++ === 0 ? first : second).promise);
    const hostA = host();
    const hostB = host();

    panel.plugin.render(hostA, props(true));
    panel.plugin.render(hostB, props(true));
    first.resolve(App);
    await Promise.resolve();
    expect(hosts).toEqual([]);
    second.resolve(App);
    await Promise.resolve();

    expect(hosts).toEqual([hostB]);
    panel.close();
  });

  test("attempts every owned cleanup when each can throw, surfacing the first failure", async () => {
    const client = devtoolsClient(devtoolsRuntime());
    const appError = new Error("app close failed");
    const { App, closes } = app(() => {
      throw appError;
    });
    const panel = new Panel(client, async () => App);

    panel.plugin.render(host(), props(true));
    await Promise.resolve();
    expect(() => panel.close()).toThrow(appError);
    expect(closes[0]).toHaveBeenCalledTimes(1);
    expect(client.trace.observed).toBe(false);
    panel.close();
    expect(closes[0]).toHaveBeenCalledTimes(1);
  });

  test("does not open an app that loads after the panel closed", async () => {
    const client = devtoolsClient(devtoolsRuntime());
    const load = Promise.withResolvers<AppClass>();
    const { App, hosts } = app();
    const panel = new Panel(client, () => load.promise);

    panel.plugin.render(host(), props(true));
    panel.close();
    load.resolve(App);
    await Promise.resolve();

    expect(hosts).toEqual([]);
  });
});
