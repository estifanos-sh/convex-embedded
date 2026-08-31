import { parseScenario, type Container, type Group, type Scenario } from "../../src/conformance.js";
import { isSemanticProtocolErrorCode, type SemanticProtocolErrorCode } from "../../src/protocol.js";
import { decodeGroup } from "./reference-codec.js";
import { evaluateReference } from "./reference.js";

export type SemanticRejectionCode = SemanticProtocolErrorCode;

export type SemanticDeliveryOutcome =
  | { status: "applied"; activated: string[] }
  | { status: "rejected"; code: SemanticRejectionCode };

export function semanticRejectionCode(error: unknown): SemanticRejectionCode {
  if (
    error !== null &&
    typeof error === "object" &&
    "name" in error &&
    error.name === "SemanticProtocolError" &&
    "code" in error &&
    isSemanticProtocolErrorCode(error.code)
  ) {
    return error.code;
  }
  throw error;
}

export class SemanticSubject {
  readonly #applied: Map<string, Group>;
  readonly #settlements: Map<string, Uint8Array>;

  constructor(
    readonly epoch: string,
    readonly containers: Container[],
    applied: readonly [string, Group][] = [],
    settlements: readonly [string, Uint8Array][] = [],
  ) {
    this.#applied = new Map(applied);
    this.#settlements = new Map(settlements);
  }

  deliver(bytes: Uint8Array): SemanticDeliveryOutcome {
    return this.deliverBatch([bytes]);
  }

  deliverBatch(batch: readonly Uint8Array[]): SemanticDeliveryOutcome {
    const groups = batch.map((bytes) => decodeGroup(bytes));
    try {
      parseScenario(this.#scenario([...this.#applied.values(), ...groups]));
    } catch (error) {
      return { status: "rejected", code: semanticRejectionCode(error) };
    }
    for (const [index, group] of groups.entries()) {
      this.#applied.set(group.id, group);
      this.#settlements.set(group.id, batch[index]!.slice());
    }
    return { status: "applied", activated: [] };
  }

  durableCount(): number {
    return this.#applied.size;
  }

  durableCounts(): { applied: number; settlements: number } {
    return { applied: this.#applied.size, settlements: this.#settlements.size };
  }

  observe(): Record<string, unknown> {
    const scenario = this.#scenario([...this.#applied.values()]);
    return evaluateReference(scenario, [...this.#applied.keys()]);
  }

  reopen(): SemanticSubject {
    return new SemanticSubject(
      this.epoch,
      structuredClone(this.containers),
      structuredClone([...this.#applied]),
      structuredClone([...this.#settlements]),
    );
  }

  #scenario(groups: Group[]): Scenario {
    return {
      format: "convex-crdt-scenario/v1",
      law: "semantic.invalid",
      name: "semantic validation subject",
      epoch: this.epoch,
      containers: this.containers,
      groups,
      deliveries: [groups.map(({ id }) => id)],
      prefixes: [],
      expected: {},
    };
  }
}
