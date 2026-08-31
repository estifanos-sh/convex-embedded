import type { DeliveryOutcome, Group } from "../../src/conformance.js";

export type ScheduleEvent =
  | { type: "deliver"; id: string; required: boolean }
  | { type: "reopen"; required: false };

type LedgerState = {
  applied: string[];
  pending: string[];
};

const UTF8 = new TextEncoder();

function compareUtf8(left: string, right: string): number {
  const leftBytes = UTF8.encode(left);
  const rightBytes = UTF8.encode(right);
  const length = Math.min(leftBytes.length, rightBytes.length);
  for (let index = 0; index < length; index += 1) {
    const difference = leftBytes[index]! - rightBytes[index]!;
    if (difference !== 0) return difference;
  }
  return leftBytes.length - rightBytes.length;
}

/**
 * A deliberately narrow oracle for transport settlement. It knows dependency ids and durable
 * settlement states, but it never decodes bytes or evaluates CRDT values. Keeping it separate from
 * the merge subject makes schedule assertions independent of the subject's delivery bookkeeping.
 */
export class DependencySettlementLedger {
  readonly #groups: Map<string, Group>;
  readonly #applied: Set<string>;
  readonly #pending: Set<string>;

  constructor(groups: readonly Group[], state?: LedgerState) {
    this.#groups = new Map(groups.map((group) => [group.id, group]));
    if (this.#groups.size !== groups.length) throw new Error("ledger contains duplicate group ids");
    this.#applied = new Set(state?.applied);
    this.#pending = new Set(state?.pending);
  }

  deliver(id: string): DeliveryOutcome {
    const group = this.#groups.get(id);
    if (group === undefined) throw new Error(`ledger does not know group ${id}`);
    if (this.#applied.has(id)) return { status: "duplicate", settlement: "applied" };
    if (this.#pending.has(id)) return { status: "pending" };
    if (!group.dependencyGroupIds.every((dependency) => this.#applied.has(dependency))) {
      this.#pending.add(id);
      return { status: "pending" };
    }

    this.#applied.add(id);
    const activated: string[] = [];
    let changed = true;
    while (changed) {
      changed = false;
      for (const pendingId of this.#pending) {
        const pending = this.#groups.get(pendingId);
        if (pending === undefined) throw new Error(`ledger lost pending group ${pendingId}`);
        if (!pending.dependencyGroupIds.every((dependency) => this.#applied.has(dependency)))
          continue;
        this.#pending.delete(pendingId);
        this.#applied.add(pendingId);
        activated.push(pendingId);
        changed = true;
      }
    }
    activated.sort(compareUtf8);
    return { status: "applied", activated };
  }

  reopen(): DependencySettlementLedger {
    return new DependencySettlementLedger([...this.#groups.values()], {
      applied: [...this.#applied],
      pending: [...this.#pending],
    });
  }
}

export function topologicalDeliveries(
  groups: readonly Group[],
  maximumGroups: number,
  maximumDeliveries: number,
): string[][] {
  if (groups.length === 0 || groups.length > maximumGroups) {
    throw new Error(`generated DAG must contain 1..${maximumGroups} groups`);
  }
  const byId = new Map(groups.map((group) => [group.id, group]));
  if (byId.size !== groups.length) throw new Error("generated DAG contains duplicate group ids");
  for (const group of groups) {
    for (const dependency of group.dependencyGroupIds) {
      if (!byId.has(dependency))
        throw new Error(`${group.id} has external dependency ${dependency}`);
    }
  }

  const deliveries: string[][] = [];
  const visit = (prefix: string[], remaining: Set<string>): void => {
    if (remaining.size === 0) {
      deliveries.push(prefix);
      if (deliveries.length > maximumDeliveries) {
        throw new Error(`generated DAG exceeds ${maximumDeliveries} topological deliveries`);
      }
      return;
    }
    const delivered = new Set(prefix);
    const ready = [...remaining]
      .filter((id) =>
        byId.get(id)!.dependencyGroupIds.every((dependency) => delivered.has(dependency)),
      )
      .sort(compareUtf8);
    if (ready.length === 0) throw new Error("generated dependency graph contains a cycle");
    for (const id of ready) {
      const next = new Set(remaining);
      next.delete(id);
      visit([...prefix, id], next);
    }
  };
  visit([], new Set(byId.keys()));
  return deliveries;
}

export function scheduleEvents(
  delivery: readonly string[],
  mode: "once" | "duplicate" | "reopen" | "duplicate-reopen",
): ScheduleEvent[] {
  const events: ScheduleEvent[] = [];
  for (const id of delivery) {
    events.push({ type: "deliver", id, required: true });
    if (mode === "duplicate" || mode === "duplicate-reopen") {
      events.push({ type: "deliver", id, required: false });
    }
    if (mode === "reopen" || mode === "duplicate-reopen") {
      events.push({ type: "reopen", required: false });
    }
  }
  return events;
}

export function minimizeOptionalEvents(
  events: readonly ScheduleEvent[],
  stillFails: (candidate: readonly ScheduleEvent[]) => boolean,
): ScheduleEvent[] {
  let minimized = [...events];
  for (let index = minimized.length - 1; index >= 0; index -= 1) {
    if (minimized[index]!.required) continue;
    const candidate = [...minimized.slice(0, index), ...minimized.slice(index + 1)];
    if (!stillFails(candidate)) continue;
    minimized = candidate;
  }
  return minimized;
}
