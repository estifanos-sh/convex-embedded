import type { Group } from "../../src/protocol.js";
import type {
  MaintenanceCommand,
  MaintenanceDeliveryOutcome,
  MaintenanceOutcome,
  MaintenanceRejectionCode,
  MaintenanceScenario,
} from "./maintenance.js";
import { decodeGroup, hexFromBytes } from "./reference-codec.js";
import { evaluateReference } from "./reference.js";

type Settlement =
  | { canonical: string; status: "applied" }
  | { canonical: string; status: "rejected"; code: MaintenanceRejectionCode };

type Checkpoint = {
  epoch: string;
  through: string[];
  groups: [string, Group][];
};

type Replica = {
  epoch: string;
  checkpoint: string;
  frontier: string[];
};

type Revision = {
  epoch: string;
  frontier: string[];
  groups: [string, Group][];
};

type Anchor = {
  containerId: string;
  token: string;
  side: "before" | "after";
};

type DurableMaintenanceState = {
  epoch: string;
  baseGroups: [string, Group][];
  applied: [string, Group][];
  pending: [string, { canonical: string; group: Group }][];
  settlements: [string, Settlement][];
  checkpoints: [string, Checkpoint][];
  activeCheckpoint: { id: string; epoch: string; frontier: string[] };
  replicas: [string, Replica][];
  revisions: [string, Revision][];
  anchors: [string, Anchor][];
  activeRevision?: string;
  originFrontier: string[];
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

function groupIdFromOperation(id: string): string {
  return id.slice(0, id.lastIndexOf(":"));
}

function unicodeScalarCount(value: string): number {
  let count = 0;
  for (const _scalar of value) count += 1;
  return count;
}

export class MaintenanceSubject {
  #epoch: string;
  readonly #baseGroups: Map<string, Group>;
  readonly #applied: Map<string, Group>;
  readonly #pending: Map<string, { canonical: string; group: Group }>;
  readonly #settlements: Map<string, Settlement>;
  readonly #checkpoints: Map<string, Checkpoint>;
  #activeCheckpoint: { id: string; epoch: string; frontier: string[] };
  readonly #replicas: Map<string, Replica>;
  readonly #revisions: Map<string, Revision>;
  readonly #anchors: Map<string, Anchor>;
  #activeRevision: string | undefined;
  #originFrontier: string[];

  constructor(
    readonly scenario: MaintenanceScenario,
    durable?: DurableMaintenanceState,
  ) {
    this.#epoch = durable?.epoch ?? scenario.initialEpoch;
    this.#baseGroups = new Map(durable?.baseGroups);
    this.#applied = new Map(durable?.applied);
    this.#pending = new Map(durable?.pending);
    this.#settlements = new Map(durable?.settlements);
    this.#checkpoints = new Map(durable?.checkpoints);
    this.#activeCheckpoint = durable?.activeCheckpoint ?? {
      id: "origin:" + this.#epoch,
      epoch: this.#epoch,
      frontier: [],
    };
    this.#replicas = new Map(durable?.replicas);
    this.#revisions = new Map(durable?.revisions);
    this.#anchors = new Map(durable?.anchors);
    this.#activeRevision = durable?.activeRevision;
    this.#originFrontier = durable?.originFrontier ?? [];
  }

  deliver(bytes: Uint8Array): MaintenanceDeliveryOutcome {
    const group = decodeGroup(bytes);
    const canonical = hexFromBytes(bytes);
    const settled = this.#settlements.get(group.id);
    if (settled !== undefined) {
      if (settled.canonical !== canonical) {
        return { status: "rejected", code: "identityConflict" };
      }
      return settled.status === "applied"
        ? { status: "duplicate", settlement: "applied" }
        : {
            status: "duplicate",
            settlement: "rejected",
            code: settled.code,
          };
    }
    const pending = this.#pending.get(group.id);
    if (pending !== undefined && pending.canonical !== canonical) {
      return { status: "rejected", code: "identityConflict" };
    }
    if (group.epoch !== this.#epoch) {
      this.#pending.delete(group.id);
      return this.#reject(group.id, canonical, "staleEpoch");
    }
    if (!group.dependencyGroupIds.every((dependency) => this.#semanticGroups().has(dependency))) {
      this.#pending.set(group.id, { canonical, group });
      return { status: "pending" };
    }
    this.#apply(group, canonical);
    const activated: string[] = [];
    let changed = true;
    while (changed) {
      changed = false;
      for (const [id, candidate] of this.#pending) {
        if (candidate.group.epoch !== this.#epoch) continue;
        if (
          !candidate.group.dependencyGroupIds.every((dependency) =>
            this.#semanticGroups().has(dependency),
          )
        ) {
          continue;
        }
        this.#pending.delete(id);
        this.#apply(candidate.group, candidate.canonical);
        activated.push(id);
        changed = true;
      }
    }
    activated.sort(compareUtf8);
    return { status: "applied", activated };
  }

  maintain(command: MaintenanceCommand): MaintenanceOutcome {
    switch (command.kind) {
      case "checkpoint":
        return this.#checkpoint(command.id, command.through);
      case "collect":
        return this.#collect(command.checkpoint, command.through);
      case "replicaAdvance":
        return this.#replicaAdvance(command);
      case "revisionCreate":
        return this.#revisionCreate(command.revision);
      case "revisionRemove":
        return this.#revisionRemove(command.revision);
      case "anchorCreate":
        return this.#anchorCreate(command.anchor, command.containerId, command.token, command.side);
      case "anchorRemove":
        return this.#anchors.delete(command.anchor)
          ? { status: "applied" }
          : { status: "duplicate" };
      case "restore":
        return this.#restore(command.revision, command.nextEpoch);
    }
  }

  observe(): Record<string, unknown> {
    const groups = this.#semanticGroups();
    const projected = [...groups.values()].map((group) => ({
      ...group,
      // A restored checkpoint is the new epoch's immutable origin. This projection flag is
      // not reauthoring: identities and operations remain byte-for-byte the retained snapshot.
      epoch: this.#epoch,
    }));
    return evaluateReference(
      {
        format: "convex-crdt-scenario/v1",
        law: this.scenario.laws[0] ?? "maintenance",
        name: this.scenario.name,
        epoch: this.#epoch,
        containers: this.scenario.containers,
        groups: projected,
        deliveries: [projected.map(({ id }) => id)],
        prefixes: [],
        expected: {},
      },
      projected.map(({ id }) => id),
    );
  }

  reopen(): MaintenanceSubject {
    return new MaintenanceSubject(
      this.scenario,
      structuredClone({
        epoch: this.#epoch,
        baseGroups: [...this.#baseGroups],
        applied: [...this.#applied],
        pending: [...this.#pending],
        settlements: [...this.#settlements],
        checkpoints: [...this.#checkpoints],
        activeCheckpoint: this.#activeCheckpoint,
        replicas: [...this.#replicas],
        revisions: [...this.#revisions],
        anchors: [...this.#anchors],
        activeRevision: this.#activeRevision,
        originFrontier: this.#originFrontier,
      }),
    );
  }

  #semanticGroups(): Map<string, Group> {
    const groups = new Map<string, Group>();
    for (const [id, group] of this.#baseGroups) {
      groups.set(id, { ...group, epoch: this.#epoch });
    }
    for (const [id, group] of this.#applied) {
      groups.set(id, {
        ...group,
        epoch: this.#epoch,
        dependencyGroupIds: [
          ...new Set([...group.dependencyGroupIds, ...this.#originFrontier]),
        ].sort(compareUtf8),
      });
    }
    return groups;
  }

  #apply(group: Group, canonical: string): void {
    this.#applied.set(group.id, group);
    this.#settlements.set(group.id, { canonical, status: "applied" });
  }

  #reject(
    id: string,
    canonical: string,
    code: MaintenanceRejectionCode,
  ): MaintenanceDeliveryOutcome {
    this.#settlements.set(id, { canonical, status: "rejected", code });
    return { status: "rejected", code };
  }

  #closure(frontier: readonly string[]): Map<string, Group> | undefined {
    const groups = this.#semanticGroups();
    const result = new Map<string, Group>();
    let available = true;
    const visit = (id: string): void => {
      if (result.has(id)) return;
      const group = groups.get(id);
      if (group === undefined) {
        available = false;
        return;
      }
      for (const dependency of group.dependencyGroupIds) visit(dependency);
      result.set(id, group);
    };
    for (const id of frontier) visit(id);
    return available ? result : undefined;
  }

  #checkpoint(id: string, through: string[]): MaintenanceOutcome {
    const existing = this.#checkpoints.get(id);
    if (existing !== undefined) {
      return existing.epoch === this.#epoch &&
        JSON.stringify(existing.through) === JSON.stringify(through)
        ? { status: "duplicate" }
        : { status: "rejected", code: "identityConflict" };
    }
    const groups = this.#closure(through);
    if (groups === undefined) return { status: "rejected", code: "frontierUnavailable" };
    this.#checkpoints.set(id, {
      epoch: this.#epoch,
      through,
      groups: [...groups],
    });
    this.#activeCheckpoint = { id, epoch: this.#epoch, frontier: [...through] };
    return { status: "applied" };
  }

  #collect(checkpointId: string, through: string[]): MaintenanceOutcome {
    const checkpoint = this.#checkpoints.get(checkpointId);
    if (checkpoint === undefined) return { status: "rejected", code: "checkpointMissing" };
    if (
      checkpoint.epoch !== this.#epoch ||
      JSON.stringify(checkpoint.through) !== JSON.stringify(through)
    ) {
      return { status: "rejected", code: "staleEpoch" };
    }
    const collected = new Set(checkpoint.groups.map(([id]) => id));
    this.#baseGroups.clear();
    for (const [id, group] of checkpoint.groups) this.#baseGroups.set(id, group);
    for (const id of collected) this.#applied.delete(id);
    return { status: "collected", retained: this.#retentionRoots(collected) };
  }

  #retentionRoots(collected: ReadonlySet<string>): string[] {
    const roots: string[] = [];
    const groups = this.#semanticGroups();
    for (const [replica, record] of this.#replicas) {
      if (
        record.epoch === this.#epoch &&
        [...collected].some((id) => !this.#frontierCovers(record.frontier, id, groups))
      ) {
        roots.push("replica:" + replica);
      }
    }
    for (const [revision, snapshot] of this.#revisions) {
      if (snapshot.groups.some(([id]) => collected.has(id))) roots.push("revision:" + revision);
    }
    for (const [anchor, value] of this.#anchors) {
      if (collected.has(groupIdFromOperation(value.token))) roots.push("anchor:" + anchor);
    }
    for (const id of collected) {
      const group = groups.get(id);
      if (
        group !== undefined &&
        !group.operations.some((operation) => operation.type === "groupVisibilityAssign")
      ) {
        roots.push("visibility:" + group.actorId + ":" + group.counter);
      }
    }
    for (const [id] of this.#pending) roots.push("pending:" + id);
    return [...new Set(roots)].sort(compareUtf8);
  }

  #frontierCovers(
    frontier: readonly string[],
    groupId: string,
    groups = this.#semanticGroups(),
  ): boolean {
    const reaches = (id: string): boolean => {
      if (id === groupId) return true;
      return groups.get(id)?.dependencyGroupIds.some(reaches) ?? false;
    };
    return frontier.some(reaches);
  }

  #replicaAdvance(
    command: Extract<MaintenanceCommand, { kind: "replicaAdvance" }>,
  ): MaintenanceOutcome {
    if (command.epoch !== this.#epoch) {
      return { status: "rejected", code: "staleEpoch" };
    }
    const previous = this.#replicas.get(command.replica);
    if (
      previous?.epoch === command.epoch &&
      previous.checkpoint === command.checkpoint &&
      JSON.stringify(previous.frontier) === JSON.stringify(command.frontier)
    ) {
      return { status: "duplicate" };
    }
    if (
      !this.#checkpointAvailable(command.checkpoint) ||
      command.frontier.some((id) => !this.#semanticGroups().has(id))
    ) {
      return { status: "rejected", code: "frontierUnavailable" };
    }
    if (
      previous !== undefined &&
      (previous.epoch !== command.epoch ||
        previous.frontier.some((id) => !this.#frontierCovers(command.frontier, id)))
    ) {
      return { status: "rejected", code: "frontierRegression" };
    }
    this.#replicas.set(command.replica, {
      epoch: command.epoch,
      checkpoint: command.checkpoint,
      frontier: command.frontier,
    });
    return { status: "applied" };
  }

  #revisionCreate(revision: string): MaintenanceOutcome {
    if (this.#revisions.has(revision)) return { status: "duplicate" };
    this.#revisions.set(revision, {
      epoch: this.#epoch,
      frontier: this.#currentFrontier(),
      groups: [...this.#semanticGroups()],
    });
    return { status: "applied" };
  }

  #revisionRemove(revision: string): MaintenanceOutcome {
    if (!this.#revisions.has(revision)) return { status: "rejected", code: "revisionMissing" };
    if (this.#activeRevision === revision) {
      return { status: "rejected", code: "revisionActive" };
    }
    this.#revisions.delete(revision);
    return { status: "applied" };
  }

  #anchorCreate(
    anchor: string,
    containerId: string,
    token: string,
    side: "before" | "after",
  ): MaintenanceOutcome {
    const available = this.#anchorTokenAvailable(containerId, token);
    if (!available) return { status: "rejected", code: "anchorUnavailable" };
    const existing = this.#anchors.get(anchor);
    if (existing !== undefined) {
      return existing.containerId === containerId &&
        existing.token === token &&
        existing.side === side
        ? { status: "duplicate" }
        : { status: "rejected", code: "identityConflict" };
    }
    this.#anchors.set(anchor, { containerId, token, side });
    return { status: "applied" };
  }

  #restore(revision: string, nextEpoch: string): MaintenanceOutcome {
    const snapshot = this.#revisions.get(revision);
    if (snapshot === undefined) return { status: "rejected", code: "revisionMissing" };
    if (this.#activeRevision === revision && nextEpoch === this.#epoch) {
      return { status: "duplicate" };
    }
    if (BigInt(nextEpoch) <= BigInt(this.#epoch)) {
      return { status: "rejected", code: "staleEpoch" };
    }
    const previous = this.#epoch;
    this.#epoch = nextEpoch;
    this.#baseGroups.clear();
    for (const [id, group] of snapshot.groups) this.#baseGroups.set(id, group);
    this.#applied.clear();
    this.#activeRevision = revision;
    this.#originFrontier = [...snapshot.frontier];
    this.#activeCheckpoint = {
      id: "revision:" + revision,
      epoch: nextEpoch,
      frontier: [...snapshot.frontier],
    };
    return { status: "restored", from: previous, to: nextEpoch };
  }

  #checkpointAvailable(id: string): boolean {
    if (this.#activeCheckpoint.id === id && this.#activeCheckpoint.epoch === this.#epoch) {
      return true;
    }
    return this.#checkpoints.get(id)?.epoch === this.#epoch;
  }

  #currentFrontier(): string[] {
    const groups = this.#semanticGroups();
    const dependencyGroupIds = new Set(
      [...groups.values()].flatMap(({ dependencyGroupIds: values }) => values),
    );
    return [...groups.keys()].filter((id) => !dependencyGroupIds.has(id)).sort(compareUtf8);
  }

  #anchorTokenAvailable(containerId: string, token: string): boolean {
    const scalar = token.match(/^(.*)\/(0|[1-9][0-9]*)$/);
    const operationId = scalar?.[1] ?? token;
    for (const group of this.#semanticGroups().values()) {
      for (const operation of group.operations) {
        if (operation.id !== operationId || !("containerId" in operation)) continue;
        if (operation.containerId !== containerId) return false;
        if (scalar !== null) {
          return (
            operation.type === "textInsert" &&
            BigInt(scalar[2]!) < BigInt(unicodeScalarCount(operation.text))
          );
        }
        return (
          operation.type === "sequenceInsert" ||
          operation.type === "sequenceMove" ||
          operation.type === "treeInsert" ||
          operation.type === "treeMove"
        );
      }
    }
    return false;
  }
}
