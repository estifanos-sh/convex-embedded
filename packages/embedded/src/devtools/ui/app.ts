/// <reference lib="dom" />

import { handle } from "../../client/handle";
import type { PanelClient } from "../panel";
import type { Spans } from "../spans";
import { el, styleText } from "./dom";
import { ActivityTab } from "./tabs/activity";
import { DataTab } from "./tabs/data";
import { keys } from "./tabs/keys";
import { peers } from "./tabs/peers";
import { ReportTab } from "./tabs/report";
import { ReplicationTab } from "./tabs/replication";
import type { Panel } from "../../../../../docs/spec/runtime/client.yaml";

const ACTIVE_KEY = "convex-embedded-devtools-tab";

/** {@link Panel} */
export interface Frame {
  open(host: HTMLElement): void;
  close(): void;
}

export interface Tab extends Frame {
  readonly id: string;
  readonly label: string;
  /** {@link Panel} */
  show(active: boolean): void;
}

/** {@link Panel} */
export class App implements Frame {
  readonly tabs: readonly Tab[];
  private readonly opened = new Set<Tab>();
  private slots: Array<{ tab: Tab; button: HTMLButtonElement; section: HTMLElement }> = [];
  private host: HTMLElement | undefined;

  constructor(client: PanelClient, spans: Spans) {
    this.tabs = [
      new ActivityTab(spans),
      new DataTab(client),
      new ReplicationTab(client, spans),
      new ReportTab("peers", "Peers", client[handle].peers, peers),
      new ReportTab("keys", "Keys", client[handle].keys, keys),
    ];
  }

  open(host: HTMLElement): void {
    this.host = host;
    this.slots = this.tabs.map((tab) => ({
      tab,
      button: el("button", {
        className: "ce-tab",
        on: { click: () => this.select(tab.id) },
        text: tab.label,
      }),
      section: el("section", { className: "ce-tab-panel" }),
    }));
    const root = el(
      "div",
      { className: "ce-root" },
      el("nav", { className: "ce-tabs" }, ...this.slots.map((slot) => slot.button)),
      el("main", { className: "ce-panel" }, ...this.slots.map((slot) => slot.section)),
    );
    host.replaceChildren(
      el("style", { text: styleText }),
      el("div", { className: "ce-mount" }, root),
    );
    const stored = localStorage.getItem(ACTIVE_KEY);
    this.select(this.tabs.find((tab) => tab.id === stored)?.id ?? "data");
  }

  close(): void {
    for (const tab of this.opened) tab.close();
    this.opened.clear();
    this.host?.replaceChildren();
    this.host = undefined;
  }

  /** {@link Panel} */
  select(id: string): void {
    localStorage.setItem(ACTIVE_KEY, id);
    for (const { tab, button, section } of this.slots) {
      const active = tab.id === id;
      button.dataset.active = String(active);
      section.dataset.active = String(active);
      section.ariaHidden = String(!active);
      if (active && !this.opened.has(tab)) {
        this.opened.add(tab);
        tab.open(section);
      }
      if (this.opened.has(tab)) tab.show(active);
    }
  }
}
