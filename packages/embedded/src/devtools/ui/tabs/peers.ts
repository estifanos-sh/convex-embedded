/// <reference lib="dom" />

import { handle } from "../../../client/handle";
import { Hex } from "../../../lib/digest";
import type { PeersLink } from "../../../storage/call";
import type { Peers } from "../../../storage/peer";
import type { PanelClient } from "../../panel";
import { badge, el, empty, metrics, replace, section, table } from "../dom";
import type { Tab } from "../app";
import type { Observed } from "../../../../../../docs/spec/sync/peers.yaml";

/**
 * The store's session as the core's `peers` report states it: the endpoint, the members wanted
 * and their links, the routes the tree chose and what the link machine counted. The report is
 * observed only while this tab is shown ({@link Observed}).
 */
export class PeersTab implements Tab {
  readonly id = "peers";
  readonly label = "Peers";
  private stop: (() => void) | undefined;
  private readonly body = el("div", { className: "ce-page-body" });

  constructor(private readonly client: Pick<PanelClient, typeof handle>) {}

  open(host: HTMLElement): void {
    host.replaceChildren(el("section", { className: "ce-page" }, this.body));
  }

  close(): void {
    this.show(false);
  }

  /** Observes the report only while the tab is shown. */
  show(active: boolean): void {
    if (active) {
      this.stop ??= this.client[handle].peers.subscribe(() => this.render());
      this.render();
    } else {
      this.stop?.();
      this.stop = undefined;
    }
  }

  private render(): void {
    const peers = this.client[handle].peers.get();
    replace(
      this.body,
      peers === undefined
        ? empty("Waiting for the core's first peers report.")
        : el(
            "div",
            {},
            endpoint(peers),
            section(
              "Members",
              peers.members.length === 0
                ? empty("No member of this principal is listed in the directory.")
                : table(
                    ["Key", "Author", "Relay", "Addresses", "Link", "Dialed", "State"],
                    peers.members.map((member) => [
                      short(member.key),
                      String(member.index),
                      member.relay ?? "",
                      `${member.v4} v4 · ${member.v6} v6`,
                      member.link === undefined ? "" : String(member.link.link),
                      member.link === undefined ? "" : member.link.dialed ? "dialed" : "accepted",
                      member.link === undefined ? badge("unlinked") : state(member.link),
                    ]),
                  ),
            ),
            peers.strangers.length === 0
              ? null
              : section(
                  "Links to no member",
                  table(
                    ["Link", "Key", "Dialed", "State"],
                    peers.strangers.map((link) => [
                      String(link.link),
                      short(link.key),
                      link.dialed ? "dialed" : "accepted",
                      state(link),
                    ]),
                  ),
                ),
            section(
              "Routes",
              peers.routes.length === 0
                ? empty("No author's frames are routed yet.")
                : table(
                    ["Author", "Upstream link", "Leaving", "Held through"],
                    peers.routes.map((route) => [
                      String(route.author),
                      route.link === undefined ? "" : String(route.link),
                      route.leaving ? "yes" : "",
                      String(route.held),
                    ]),
                  ),
            ),
            frames(peers),
          ),
    );
  }
}

function endpoint(peers: Peers): HTMLElement {
  const { counts } = peers;
  return el(
    "div",
    {},
    el(
      "div",
      { className: "ce-section" },
      el("h3", { text: "Endpoint" }),
      el(
        "div",
        { className: "ce-kv" },
        el("span", { text: "Session" }),
        el("span", {}, badge(peers.open ? "open" : "closed", peers.open ? "success" : "neutral")),
        el("span", { text: "Endpoint" }),
        el(
          "span",
          {},
          badge(peers.endpoint ? "open" : "closed", peers.endpoint ? "success" : "neutral"),
        ),
        el("span", { text: "Key" }),
        el("span", { text: peers.key === undefined ? "" : Hex.encode(peers.key) }),
        el("span", { text: "Author index" }),
        el("span", { text: peers.index === undefined ? "unassigned" : String(peers.index) }),
        el("span", { text: "Relay" }),
        el(
          "span",
          {},
          peers.relay ?? "none",
          " ",
          peers.relay === undefined
            ? null
            : badge(
                peers.relayed ? "up" : (peers.down ?? "connecting"),
                peers.relayed ? "success" : peers.down === undefined ? "pending" : "error",
              ),
        ),
        el("span", { text: "Links" }),
        el("span", { text: String(peers.links) }),
        el("span", { text: "Last refused" }),
        el("span", { text: peers.refused ?? "" }),
      ),
    ),
    counts === undefined
      ? null
      : metrics([
          { label: "Links opened", value: counts.opened },
          { label: "Links ended", value: counts.ended },
          { label: "Datagrams in/out", value: `${counts.datagramsIn}/${counts.datagramsOut}` },
          { label: "Bytes in", value: counts.bytesIn },
          { label: "Bytes out", value: counts.bytesOut },
          { label: "Relayed in/out", value: `${counts.relayIn}/${counts.relayOut}` },
          { label: "Direct paths", value: counts.direct },
          { label: "Rounds", value: counts.rounds },
          { label: "Reflexive", value: counts.reflexive },
        ]),
  );
}

function frames({ frames }: Peers): HTMLElement {
  return section(
    "Frames",
    frames === undefined
      ? empty("No session runs: nothing is framed.")
      : metrics([
          { label: "Frames sent", value: frames.frames },
          { label: "Frame bytes", value: frames.frameBytes },
          { label: "Duplicates", value: frames.duplicates },
          { label: "Coalesced", value: frames.coalesced },
          { label: "Waiting", value: frames.waiting, warn: frames.waiting > 0 },
          { label: "Held back", value: frames.held },
          { label: "Verdicts", value: frames.verdicts },
          { label: "Unheld verdicts", value: frames.unheld },
          { label: "Pending", value: frames.pending },
          { label: "Carried", value: frames.carried },
          { label: "Carried bytes", value: frames.carriedBytes },
          { label: "Refused", value: frames.refused, alarm: frames.refused > 0 },
          { label: "Forged", value: frames.forged, alarm: frames.forged > 0 },
          { label: "Exiled", value: frames.exiled, warn: frames.exiled > 0 },
          { label: "Strangers", value: frames.strangers, warn: frames.strangers > 0 },
          { label: "Keyring tips", value: frames.tips },
          { label: "Key records", value: frames.keys },
        ]),
  );
}

function state(link: PeersLink): HTMLElement {
  const counted = link.state === "linked" || link.state === "greeted";
  return badge(link.state, counted ? "success" : link.state === "refusing" ? "error" : "pending");
}

/** A key's first 8 hex characters, as the `peer.link` span names it. */
function short(key: Uint8Array): string {
  return Hex.encode(key).slice(0, 8);
}
