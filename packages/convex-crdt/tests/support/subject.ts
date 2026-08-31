import type {
  DeliveryOutcome,
  Group,
  RejectionCode,
  TransitionScenario,
} from "../../src/conformance.js";
import { decodeGroup, hexFromBytes } from "./reference-codec.js";
import { evaluateReference } from "./reference.js";
import { enforceNumber, LimitExceeded } from "./limits.js";

export interface ConformanceSubject {
  deliver(bytes: Uint8Array): DeliveryOutcome;
  observe(): Record<string, unknown>;
  reopen(): ConformanceSubject;
}

type Settlement =
  | { canonical: string; status: "applied" }
  | {
      canonical: string;
      status: "rejected";
      code: Exclude<RejectionCode, "identityConflict">;
    };
type DurableState = {
  applied: [string, Group][];
  pending: [string, { canonical: string; group: Group }][];
  settlements: [string, Settlement][];
};

export class ReferenceSubject implements ConformanceSubject {
  readonly #applied: Map<string, Group>;
  readonly #pending: Map<string, { canonical: string; group: Group }>;
  readonly #settlements: Map<string, Settlement>;

  constructor(
    readonly scenario: TransitionScenario,
    durable?: DurableState,
  ) {
    this.#applied = new Map(durable?.applied);
    this.#pending = new Map(durable?.pending);
    this.#settlements = new Map(durable?.settlements);
  }

  deliver(bytes: Uint8Array): DeliveryOutcome {
    let group: Group;
    try {
      group = decodeGroup(bytes);
    } catch (error) {
      if (error instanceof LimitExceeded) return { status: "rejected", code: "limitExceeded" };
      throw error;
    }
    const canonical = hexFromBytes(bytes);
    const settled = this.#settlements.get(group.id);
    if (settled !== undefined) {
      if (settled.canonical !== canonical) return { status: "rejected", code: "identityConflict" };
      return settled.status === "applied"
        ? { status: "duplicate", settlement: "applied" }
        : { status: "duplicate", settlement: "rejected", code: settled.code };
    }
    const pending = this.#pending.get(group.id);
    if (pending !== undefined) {
      return pending.canonical === canonical
        ? { status: "pending" }
        : { status: "rejected", code: "identityConflict" };
    }
    if (group.epoch !== this.scenario.epoch) {
      this.#settlements.set(group.id, { canonical, status: "rejected", code: "staleEpoch" });
      return { status: "rejected", code: "staleEpoch" };
    }
    if (!group.dependencyGroupIds.every((dependency) => this.#applied.has(dependency))) {
      try {
        enforceNumber("pendingGroupsPerField", this.#pending.size + 1);
      } catch (error) {
        if (!(error instanceof LimitExceeded)) throw error;
        this.#settlements.set(group.id, {
          canonical,
          status: "rejected",
          code: "limitExceeded",
        });
        return { status: "rejected", code: "limitExceeded" };
      }
      this.#pending.set(group.id, { canonical, group });
      return { status: "pending" };
    }
    const activation = this.#activation(group);
    try {
      enforceNumber("dependencyActivationsPerDelivery", activation.length);
    } catch (error) {
      if (!(error instanceof LimitExceeded)) throw error;
      this.#settlements.set(group.id, {
        canonical,
        status: "rejected",
        code: "limitExceeded",
      });
      return { status: "rejected", code: "limitExceeded" };
    }
    try {
      this.#meterTree(group, activation);
    } catch (error) {
      if (!(error instanceof LimitExceeded)) throw error;
      this.#settlements.set(group.id, {
        canonical,
        status: "rejected",
        code: "limitExceeded",
      });
      return { status: "rejected", code: "limitExceeded" };
    }
    this.#apply(group, canonical);
    const activated: string[] = [];
    for (const id of activation) {
      const candidate = this.#pending.get(id);
      if (candidate === undefined) throw new Error(`activation lost pending group ${id}`);
      this.#pending.delete(id);
      this.#apply(candidate.group, candidate.canonical);
      activated.push(id);
    }
    for (const candidate of this.#pending.values()) {
      if (candidate.group.dependencyGroupIds.every((dependency) => this.#applied.has(dependency))) {
        throw new Error(`activation discovery omitted ${candidate.group.id}`);
      }
    }
    activated.sort((left, right) => {
      const encoder = new TextEncoder();
      const leftBytes = encoder.encode(left);
      const rightBytes = encoder.encode(right);
      const length = Math.min(leftBytes.length, rightBytes.length);
      for (let index = 0; index < length; index += 1) {
        const difference = leftBytes[index]! - rightBytes[index]!;
        if (difference !== 0) return difference;
      }
      return leftBytes.length - rightBytes.length;
    });
    return { status: "applied", activated };
  }

  observe(): Record<string, unknown> {
    return evaluateReference(
      {
        format: "convex-crdt-scenario/v1",
        law: this.scenario.laws[0] ?? "transition",
        name: this.scenario.name,
        epoch: this.scenario.epoch,
        containers: this.scenario.containers,
        groups: [...this.#applied.values()],
        deliveries: [[...this.#applied.keys()]],
        prefixes: [],
        expected: {},
      },
      [...this.#applied.keys()],
    );
  }

  reopen(): ConformanceSubject {
    const durable = structuredClone({
      applied: [...this.#applied],
      pending: [...this.#pending],
      settlements: [...this.#settlements],
    });
    return new ReferenceSubject(this.scenario, durable);
  }

  #apply(group: Group, canonical: string): void {
    this.#applied.set(group.id, group);
    this.#settlements.set(group.id, { canonical, status: "applied" });
  }

  #activation(root: Group): string[] {
    const known = new Set(this.#applied.keys());
    known.add(root.id);
    const remaining = new Map(this.#pending);
    const activated: string[] = [];
    let changed = true;
    while (changed) {
      changed = false;
      for (const [id, candidate] of remaining) {
        if (!candidate.group.dependencyGroupIds.every((dependency) => known.has(dependency)))
          continue;
        remaining.delete(id);
        known.add(id);
        activated.push(id);
        changed = true;
      }
    }
    return activated;
  }

  #meterTree(root: Group, activation: readonly string[]): void {
    const treeContainers = new Set(
      this.scenario.containers.filter(({ kind }) => kind === "tree").map(({ id }) => id),
    );
    const activated = activation.map((id) => {
      const candidate = this.#pending.get(id);
      if (candidate === undefined) throw new Error(`activation lost pending group ${id}`);
      return candidate.group;
    });
    const incoming = [root, ...activated];
    const touched = new Set(
      incoming.flatMap(({ operations }) =>
        operations.flatMap((operation) =>
          "containerId" in operation && treeContainers.has(operation.containerId)
            ? [operation.containerId]
            : [],
        ),
      ),
    );
    if (touched.size === 0) return;
    const groups = [...this.#applied.values(), ...incoming];
    let steps = 0;
    evaluateReference(
      {
        format: "convex-crdt-scenario/v1",
        law: this.scenario.laws[0] ?? "transition",
        name: this.scenario.name,
        epoch: this.scenario.epoch,
        containers: this.scenario.containers,
        groups,
        deliveries: [groups.map(({ id }) => id)],
        prefixes: [],
        expected: {},
      },
      groups.map(({ id }) => id),
      {
        treeContainers: touched,
        treeCycleStep: () => {
          steps += 1;
          enforceNumber("treeCycleStepsPerDelivery", steps);
        },
      },
    );
  }
}
