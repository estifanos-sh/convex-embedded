/// <reference lib="dom" />

import type { DevtoolsSource } from "../core/source";
import type { EmbeddedDevtoolsView } from "../core/types";
import { el, styleText } from "./dom";
import type { Frame, Tab } from "./tab";
import { ActivityTab } from "./tabs/activity";
import { DataTab } from "./tabs/data";
import { FunctionsTab } from "./tabs/functions";
import { MergeTab } from "./tabs/merge";
import { ReplicationTab } from "./tabs/replication";
import { SchedulerTab } from "./tabs/scheduler";
import { StorageTab } from "./tabs/storage";

const ACTIVE_KEY = "convex-embedded-devtools-tab";

interface Slot {
  tab: Tab;
  button: HTMLButtonElement;
  section: HTMLElement;
}

/** The embedded devtools application inside the TanStack panel: a tab strip over one source. */
export class App implements Frame {
  readonly tabs: readonly Tab[];
  private readonly opened = new Set<Tab>();
  private slots: Slot[] = [];
  private host: HTMLElement | undefined;

  constructor(private readonly source: DevtoolsSource) {
    this.tabs = [
      new ActivityTab(source),
      new DataTab(source),
      new ReplicationTab(source),
      new MergeTab(source),
      new StorageTab(source),
      new SchedulerTab(source),
      new FunctionsTab(source),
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
    const style = el("style", { text: styleText });
    const root = el(
      "div",
      { className: "ce-root" },
      el("nav", { className: "ce-tabs" }, ...this.slots.map((slot) => slot.button)),
      el("main", { className: "ce-panel" }, ...this.slots.map((slot) => slot.section)),
    );
    host.replaceChildren(style, el("div", { className: "ce-mount" }, root));
    const stored = localStorage.getItem(ACTIVE_KEY);
    this.select(this.tabs.find((tab) => tab.id === stored)?.id ?? "data");
  }

  close(): void {
    for (const tab of this.opened) tab.close();
    this.opened.clear();
    this.host?.replaceChildren();
    this.host = undefined;
  }

  /** A tab renders on first selection and stays mounted, hidden, once opened. */
  select(id: EmbeddedDevtoolsView): void {
    localStorage.setItem(ACTIVE_KEY, id);
    for (const { tab, button, section } of this.slots) {
      const active = tab.id === id;
      button.dataset.active = String(active);
      section.dataset.active = String(active);
      section.ariaHidden = String(!active);
      if (!active || this.opened.has(tab)) continue;
      // The source read the runtime when it was constructed; a tab opened later re-reads so it
      // does not start from that older snapshot.
      if (this.opened.size > 0) void this.source.refresh();
      this.opened.add(tab);
      tab.open(section);
    }
  }
}
