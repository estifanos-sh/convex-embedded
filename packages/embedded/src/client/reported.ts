import { compare } from "../lib/compare";
import { Signal } from "../lib/signal";
import type { PeersHead, PeersPart, PeersScope } from "../storage/call";
import type { Peers, PeersFrame } from "../storage/peer";
import { peerRoom, peersState, type PeerRoom, type PeersState } from "./connection";
import type { Observed } from "../../../../docs/spec/sync/peers.yaml";
import type { Reports } from "../../../../docs/spec/runtime/client.yaml";

interface Held {
  readonly name: string;
  readonly part: PeersPart;
  readonly rooms: readonly PeerRoom[];
}

type ReportedState =
  | { kind: "unheard" }
  | { kind: "heard"; head: PeersHead; held: readonly Held[] };

/** {@link Observed} {@link Reports} */
export class Reported {
  readonly peers = new Signal<Peers | undefined>(undefined);
  readonly rooms = new Signal<PeersState | undefined>(undefined);
  private state: ReportedState = { kind: "unheard" };

  /** {@link Observed} */
  take({ report, counts }: PeersFrame): void {
    const { state } = this;
    if (report.kind === "whole")
      return this.write(
        { kind: "heard", head: report.head, held: merge([], report.parts) },
        counts,
      );
    if (state.kind === "unheard") return;
    const { head = state.head, parts, left } = report;
    const moved = new Set([...left, ...parts.map(({ scope }) => scope)].map(named));
    const kept = state.held.filter(({ name }) => !moved.has(name));
    this.write({ kind: "heard", head, held: merge(kept, parts) }, counts);
  }

  private write(
    state: Extract<ReportedState, { kind: "heard" }>,
    counts: PeersFrame["counts"],
  ): void {
    this.state = state;
    const { head, held } = state;
    const parts = held.map(({ part }) => part);
    this.peers.write(counts === undefined ? { ...head, parts } : { ...head, counts, parts });
    this.rooms.write(
      peersState(
        head,
        held.flatMap(({ rooms }) => rooms),
      ),
    );
  }
}

/** {@link Observed} */
function named({ table, row }: PeersScope): string {
  return `${table ?? ""}\0${row}`;
}

/** {@link Observed} */
function merge(kept: readonly Held[], parts: readonly PeersPart[]): readonly Held[] {
  const moved = parts
    .map((part): Held => {
      const { room } = part;
      return { name: named(part.scope), part, rooms: room === undefined ? [] : [peerRoom(room)] };
    })
    .sort((a, b) => compare(a.name, b.name));
  const held: Held[] = [];
  let at = 0;
  for (const next of moved) {
    for (let each = kept[at]; each !== undefined && each.name < next.name; each = kept[at]) {
      held.push(each);
      at += 1;
    }
    held.push(next);
  }
  return held.concat(kept.slice(at));
}
