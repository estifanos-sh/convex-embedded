import type { TanStackDevtoolsPluginProps } from "@tanstack/devtools";
import { describe, expect, test, vi } from "vitest";

import { Panel, type AppLoader, type PanelClient } from "../../src/devtools/panel";
import type { Spans } from "../../src/devtools/spans";
import type { Frame } from "../../src/devtools/ui/app";
import { Signal } from "../../src/lib/signal";
import type { EmbeddedConnectionState } from "../../src/runtime/connection";
import { handle } from "../../src/runtime/handle";
import { Trace } from "../../src/runtime/trace";

function props(devtoolsOpen: boolean): TanStackDevtoolsPluginProps {
  return { devtoolsOpen } as TanStackDevtoolsPluginProps;
}

type AppClass = new (client: PanelClient, spans: Spans) => Frame;

/** A client whose trace and connection cell the test drives directly. */
function client() {
  const connection = new Signal<EmbeddedConnectionState>({
    local: { status: "idle" },
    replication: { status: "disabled" },
  });
  return {
    trace: new Trace("test"),
    connection,
    devtools: {} as PanelClient["devtools"],
    [handle]: {} as PanelClient[typeof handle],
  };
}

/** An app class whose every instance reports where it opened, what it was given, and its close. */
function app(close: () => void = () => undefined) {
  const hosts: HTMLElement[] = [];
  const closes: Array<ReturnType<typeof vi.fn>> = [];
  const given: Spans[] = [];
  const App: AppClass = class implements Frame {
    private readonly closed = vi.fn(close);
    constructor(_client: PanelClient, spans: Spans) {
      closes.push(this.closed);
      given.push(spans);
    }
    open(host: HTMLElement): void {
      hosts.push(host);
    }
    close(): void {
      this.closed();
    }
  };
  return { App, closes, given, hosts };
}

function host(): HTMLDivElement {
  return {} as HTMLDivElement;
}

describe("the devtools panel", () => {
  test("retains spans only while shown, releases them on hide, and reopens cleanly", async () => {
    const fake = client();
    const first = Promise.withResolvers<AppClass>();
    const second = Promise.withResolvers<AppClass>();
    const { App, closes, hosts } = app();
    let loads = 0;
    const load = vi.fn<AppLoader>(() => (loads++ === 0 ? first : second).promise);
    const panel = new Panel(fake, load);
    const shell = host();

    panel.plugin.render(shell, props(false));
    expect(fake.trace.observed).toBe(false);

    panel.plugin.render(shell, props(true));
    expect(fake.trace.observed).toBe(true);
    expect(load).toHaveBeenCalledTimes(1);

    panel.plugin.render(shell, props(false));
    expect(fake.trace.observed).toBe(false);
    first.resolve(App);
    await Promise.resolve();
    expect(hosts).toEqual([]);

    panel.plugin.render(shell, props(true));
    expect(fake.trace.observed).toBe(true);
    expect(load).toHaveBeenCalledTimes(2);
    second.resolve(App);
    await Promise.resolve();
    expect(hosts).toEqual([shell]);

    panel.plugin.render(shell, props(false));
    expect(closes[0]).toHaveBeenCalledTimes(1);
    expect(fake.trace.observed).toBe(false);
    panel.close();
    panel.close();
    expect(closes[0]).toHaveBeenCalledTimes(1);
  });

  test("closes a mounted app before moving it to a new host, keeping the retained spans", async () => {
    const fake = client();
    const { App, closes, given, hosts } = app();
    const panel = new Panel(fake, async () => App);
    const hostA = host();
    const hostB = host();

    panel.plugin.render(hostA, props(true));
    await Promise.resolve();
    fake.trace.close(fake.trace.open("client.query", { function: "documents:list" }));
    panel.plugin.render(hostB, props(true));
    await Promise.resolve();

    expect(hosts).toEqual([hostA, hostB]);
    expect(closes[0]).toHaveBeenCalledTimes(1);
    expect(given[1]).toBe(given[0]);
    expect(given[0]?.signal.get().map((span) => span.name)).toEqual(["client.query"]);
    panel.close();
    expect(closes[1]).toHaveBeenCalledTimes(1);
  });

  test("does not open a pending app into a host replaced while shown", async () => {
    const first = Promise.withResolvers<AppClass>();
    const second = Promise.withResolvers<AppClass>();
    const { App, hosts } = app();
    let loads = 0;
    const panel = new Panel(client(), () => (loads++ === 0 ? first : second).promise);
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

  test("releases the trace even when the app's close throws, surfacing the failure", async () => {
    const fake = client();
    const appError = new Error("app close failed");
    const { App, closes } = app(() => {
      throw appError;
    });
    const panel = new Panel(fake, async () => App);

    panel.plugin.render(host(), props(true));
    await Promise.resolve();
    expect(() => panel.close()).toThrow(appError);
    expect(closes[0]).toHaveBeenCalledTimes(1);
    expect(fake.trace.observed).toBe(false);
    panel.close();
    expect(closes[0]).toHaveBeenCalledTimes(1);
  });

  test("does not open an app that loads after the panel closed", async () => {
    const load = Promise.withResolvers<AppClass>();
    const { App, hosts } = app();
    const panel = new Panel(client(), () => load.promise);

    panel.plugin.render(host(), props(true));
    panel.close();
    load.resolve(App);
    await Promise.resolve();

    expect(hosts).toEqual([]);
  });
});
