/// <reference lib="dom" />

import { handle } from "../../../client/handle";
import { Hex } from "../../../lib/digest";
import type { KeysReport, KeysState } from "../../../storage/call";
import type { PanelClient } from "../../panel";
import { badge, el, empty, metrics, replace, section, table } from "../dom";
import type { Tab } from "../app";
import type { Observed } from "../../../../../../docs/spec/sync/keys.yaml";
import type { Reports } from "../../../../../../docs/spec/runtime/client.yaml";

/** {@link Reports} {@link Observed} */
export class KeysTab implements Tab {
  readonly id = "keys";
  readonly label = "Keys";
  private stop: (() => void) | undefined;
  private readonly body = el("div", { className: "ce-page-body" });

  constructor(private readonly client: Pick<PanelClient, typeof handle>) {}

  open(host: HTMLElement): void {
    host.replaceChildren(el("section", { className: "ce-page" }, this.body));
  }

  close(): void {
    this.show(false);
  }

  /** {@link Reports} */
  show(active: boolean): void {
    if (active) {
      this.stop ??= this.client[handle].keys.subscribe(() => this.render());
      this.render();
    } else {
      this.stop?.();
      this.stop = undefined;
    }
  }

  private render(): void {
    const keys = this.client[handle].keys.get();
    replace(
      this.body,
      keys === undefined ? empty("Waiting for the core's first keys report.") : report(keys),
    );
  }
}

function report(keys: KeysReport): HTMLElement {
  return el(
    "div",
    {},
    metrics([
      {
        label: "State",
        value: stated(keys.state),
        warn: keys.state.kind !== "unlocked" && keys.state.kind !== "refused",
        alarm: keys.state.kind === "refused",
      },
      { label: "Devices", value: keys.devices.length },
      { label: "Keyrings", value: keys.keyrings.length },
      { label: "Reads waiting", value: keys.waiting, warn: keys.waiting > 0 },
      { label: "Watches withheld", value: keys.withheld, warn: keys.withheld > 0 },
      { label: "Refused forged", value: keys.forged, alarm: keys.forged > 0 },
      { label: "Refused shape", value: keys.shape, alarm: keys.shape > 0 },
      { label: "Unopened reads", value: keys.unopened, warn: keys.unopened > 0 },
    ]),
    section(
      "Devices",
      keys.devices.length === 0
        ? empty("No device of this account is held yet.")
        : table(
            ["Key", "Label", ""],
            keys.devices.map((device) => [
              Hex.encode(device.key),
              device.label,
              device.current ? badge("this device", "success") : null,
            ]),
          ),
    ),
    section(
      "Keyrings",
      keys.keyrings.length === 0
        ? empty("No keyring is held.")
        : table(
            [
              "Principal",
              "Length",
              "Tip",
              "Generations",
              "Members",
              "Sealers",
              "Senders",
              "Newest held",
              "",
            ],
            keys.keyrings.map((ring) => [
              ring.table === undefined
                ? `account ${ring.principal}`
                : `${ring.table} ${ring.principal}`,
              String(ring.length),
              ring.tip === undefined ? "" : Hex.encode(ring.tip).slice(0, 16),
              String(ring.generations),
              String(ring.members),
              String(ring.sealers),
              String(ring.senders),
              ring.newest ? "yes" : badge("no", "pending"),
              ring.split ? badge("split", "error") : null,
            ]),
          ),
    ),
  );
}

/** {@link Observed} */
function stated(state: KeysState): string {
  if (state.kind !== "refused") return state.kind;
  return state.refusal === undefined
    ? `refused ${state.code}`
    : `refused ${state.code} ${state.refusal}`;
}
