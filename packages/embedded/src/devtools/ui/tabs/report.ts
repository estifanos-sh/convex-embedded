/// <reference lib="dom" />

import type { Signal } from "../../../lib/signal";
import { el, empty, replace } from "../dom";
import type { Tab } from "../app";
import type { Reports } from "../../../../../../docs/spec/runtime/client.yaml";

/** {@link Reports} */
export class ReportTab<T> implements Tab {
  private stop: (() => void) | undefined;
  private readonly body = el("div", { className: "ce-page-body" });

  constructor(
    readonly id: string,
    readonly label: string,
    private readonly report: Pick<Signal<T | undefined>, "get" | "subscribe">,
    private readonly shown: (report: T) => HTMLElement,
  ) {}

  open(host: HTMLElement): void {
    host.replaceChildren(el("section", { className: "ce-page" }, this.body));
  }

  close(): void {
    this.show(false);
  }

  /** {@link Reports} */
  show(active: boolean): void {
    if (active) {
      this.stop ??= this.report.subscribe(() => this.render());
      this.render();
    } else {
      this.stop?.();
      this.stop = undefined;
    }
  }

  private render(): void {
    const report = this.report.get();
    replace(
      this.body,
      report === undefined
        ? empty(`Waiting for the core's first ${this.id} report.`)
        : this.shown(report),
    );
  }
}
