/**
 * Delivery and maintenance against one field: what each arriving group settles as, and what the
 * maintenance commands do to the state it settles into.
 *
 * Two ideas carry everything. A settlement is permanent and keyed by group identity, so the same
 * group delivered twice is a duplicate rather than a second application, and a *different* group
 * claiming that identity is a conflict rather than an overwrite. And a group whose causal
 * dependencies have not arrived is pending, not rejected — it is early, not wrong, and saying
 * otherwise would discard work that is about to become applicable.
 *
 * Restore is where the two meet. It moves the field to a new epoch, and everything still pending
 * from the old one becomes stale — those groups were authored against a history the field no longer
 * has. What does not change is the settlements: a group that already settled keeps its answer
 * across the restore, because that answer was true when it was given.
 */

import { materialize } from "./materialize.js";
import { type Scenario } from "./state.js";
import { type Container, type Group } from "./merge.js";

export type DeliveryStatus = "applied" | "pending" | "duplicate" | "rejected";
export type MaintenanceStatus = "applied" | "duplicate" | "rejected" | "restored" | "collected";

export type DeliveryResult = {
  readonly status: DeliveryStatus;
  readonly activated?: readonly string[];
  readonly settlement?: "applied" | "rejected";
  readonly code?: string;
};

export type MaintenanceResult = {
  readonly status: MaintenanceStatus;
  readonly code?: string;
  readonly from?: string;
  readonly to?: string;
  readonly retained?: readonly string[];
};

export type Command =
  | { readonly kind: "checkpoint"; readonly id: string; readonly through: readonly string[] }
  | { readonly kind: "collect"; readonly checkpoint: string; readonly through: readonly string[] }
  | {
      readonly kind: "replicaAdvance";
      readonly replica: string;
      readonly epoch: string;
      readonly checkpoint: string;
      readonly frontier: readonly string[];
    }
  | {
      readonly kind: "anchorCreate";
      readonly anchor: string;
      readonly containerId: string;
      readonly token: string;
      readonly side: string;
    }
  | { readonly kind: "anchorRemove"; readonly anchor: string }
  | { readonly kind: "revisionCreate"; readonly revision: string }
  | { readonly kind: "revisionRemove"; readonly revision: string }
  | { readonly kind: "restore"; readonly revision: string; readonly nextEpoch: string };

type Settlement = { readonly disposition: "applied" | "rejected"; readonly code?: string };

const fingerprint = (group: Group): string => JSON.stringify(group);

/**
 * The stable positions this group's operations created.
 *
 * Only a placement in an ordered container is one. A sequence or tree insert makes a place, so its
 * operation identity names it; a text insert makes one place per scalar, so the scalars name them
 * and the operation itself names none. A register assignment and a retraction make no place at all
 * — a register has no ordering, and a retraction removes rather than positions.
 *
 * An anchor over anything else would be a durable pointer into a document that never had that
 * place, and it would survive as one.
 */
const stablePositions = (group: Group): string[] =>
  group.operations.flatMap((operation) => {
    if (operation.type === "sequenceInsert" || operation.type === "treeInsert") {
      return [operation.id];
    }
    if (operation.type !== "textInsert") return [];
    const text = operation["text"] as string;
    return [...text].map((_scalar, offset) => `${operation.id}/${offset}`);
  });

export class Field {
  private epoch: string;
  /** Delivered and settled, by group id. Permanent: a settlement outlives restores and reopens. */
  private readonly settlements = new Map<string, Settlement>();
  private readonly bytes = new Map<string, string>();
  /** Applied groups, in delivery order — the causal history this field materializes from. */
  private applied: Group[] = [];
  /** Arrived but not yet applicable, held until their dependencies land. */
  private pending = new Map<string, Group>();

  private readonly checkpoints = new Map<string, readonly string[]>();
  private readonly replicas = new Map<string, string>();
  private readonly frontiers = new Map<string, readonly string[]>();
  private readonly anchors = new Map<string, string>();
  private readonly revisions = new Map<
    string,
    { readonly applied: Group[]; readonly epoch: string }
  >();
  private activeRevision: string | null = null;
  /**
   * The restored base's frontier — the groups nothing else in the base depends on.
   *
   * Everything authored into the restored epoch stands causally on top of it. Without that a group
   * carried over by the restore would keep the causal height it earned in the old epoch and could
   * outrank a group written after the restore, which would make restoring a document and then
   * editing it leave the edit losing to what it replaced.
   */
  private restoreFrontier: readonly string[] = [];

  constructor(
    private readonly containers: readonly Container[],
    initialEpoch: string,
  ) {
    this.epoch = initialEpoch;
  }

  /**
   * Deliver one group.
   *
   * Identity is settled before anything else is considered, including the epoch. A group that has
   * already been answered gets that answer back whatever the field has done since — which is what
   * makes a retry safe across a restore that would otherwise make it stale.
   */
  deliver(group: Group): DeliveryResult {
    const settled = this.settlements.get(group.id);
    if (settled !== undefined) {
      if (this.bytes.get(group.id) === fingerprint(group)) {
        return {
          status: "duplicate",
          settlement: settled.disposition,
          ...(settled.code === undefined ? {} : { code: settled.code }),
        };
      }
      // A different group under a settled identity is not an update. Accepting it would rewrite
      // history that peers have already merged.
      return { status: "rejected", code: "identityConflict" };
    }

    if (group.epoch !== this.epoch) {
      this.settlements.set(group.id, { disposition: "rejected", code: "staleEpoch" });
      this.bytes.set(group.id, fingerprint(group));
      return { status: "rejected", code: "staleEpoch" };
    }

    if (!this.satisfied(group)) {
      // Early, not wrong. Nothing is settled: the group is expected to become applicable, and
      // settling it now would refuse work that is about to be legitimate.
      this.pending.set(group.id, group);
      return { status: "pending" };
    }

    this.commit(group);
    return { status: "applied", activated: this.drain() };
  }

  private satisfied(group: Group): boolean {
    return group.dependencyGroupIds.every((id) => this.applied.some((each) => each.id === id));
  }

  private commit(group: Group): void {
    const beneath = this.restoreFrontier.filter((id) => id !== group.id);
    const placed =
      beneath.length === 0
        ? group
        : {
            ...group,
            dependencyGroupIds: [...new Set([...group.dependencyGroupIds, ...beneath])],
          };
    this.applied.push(placed);
    this.settlements.set(group.id, { disposition: "applied" });
    this.bytes.set(group.id, fingerprint(group));
  }

  /** Apply everything the newly applied group unblocked, and report it in delivery order. */
  private drain(): string[] {
    const activated: string[] = [];
    for (;;) {
      const next = [...this.pending.values()].find(
        (group) => group.epoch === this.epoch && this.satisfied(group),
      );
      if (next === undefined) return activated;
      this.pending.delete(next.id);
      this.commit(next);
      activated.push(next.id);
    }
  }

  maintain(command: Command): MaintenanceResult {
    switch (command.kind) {
      case "checkpoint": {
        const held = this.checkpoints.get(command.id);
        if (held !== undefined) return { status: "duplicate" };
        // A cut through a group nobody has delivered describes a history this field has not seen.
        if (!this.reachable(command.through)) {
          return { status: "rejected", code: "frontierUnavailable" };
        }
        this.checkpoints.set(command.id, command.through);
        return { status: "applied" };
      }
      case "collect": {
        // Collection needs a checkpoint to collect against: without one there is no cut proving
        // what is safe to drop.
        if (!this.checkpoints.has(command.checkpoint)) {
          return { status: "rejected", code: "checkpointMissing" };
        }
        return { status: "collected", retained: this.retentionRoots(command.through) };
      }
      case "replicaAdvance": {
        const at = this.replicas.get(command.replica);
        const frontier = `${command.epoch}/${command.checkpoint}/${command.frontier.join(",")}`;
        if (at === frontier) return { status: "duplicate" };
        if (!this.reachable(command.frontier)) {
          return { status: "rejected", code: "frontierUnavailable" };
        }
        // A replica's frontier only moves forward. Accepting a regression would let a device claim
        // it had forgotten work, and collection would then drop what it still needs.
        const previous = this.frontiers.get(command.replica);
        if (previous !== undefined && !this.dominates(command.frontier, previous)) {
          return { status: "rejected", code: "frontierRegression" };
        }
        this.replicas.set(command.replica, frontier);
        this.frontiers.set(command.replica, command.frontier);
        return { status: "applied" };
      }
      case "anchorCreate": {
        if (this.anchors.get(command.anchor) === command.token) return { status: "duplicate" };
        // An anchor names a position that exists. One over an identity nothing authored would be a
        // durable pointer into a document that never had that place.
        const available = this.applied.some((group) =>
          stablePositions(group).includes(command.token),
        );
        if (!available) return { status: "rejected", code: "anchorUnavailable" };
        this.anchors.set(command.anchor, command.token);
        return { status: "applied" };
      }
      case "anchorRemove": {
        if (!this.anchors.has(command.anchor)) return { status: "duplicate" };
        this.anchors.delete(command.anchor);
        return { status: "applied" };
      }
      case "revisionCreate": {
        if (this.revisions.has(command.revision)) return { status: "duplicate" };
        this.revisions.set(command.revision, { applied: [...this.applied], epoch: this.epoch });
        return { status: "applied" };
      }
      case "revisionRemove": {
        if (!this.revisions.has(command.revision)) {
          return { status: "rejected", code: "revisionMissing" };
        }
        // The revision the field is currently restored through is not removable: it is the origin
        // the present state is defined against.
        if (this.activeRevision === command.revision) {
          return { status: "rejected", code: "revisionActive" };
        }
        this.revisions.delete(command.revision);
        return { status: "applied" };
      }
      case "restore": {
        const revision = this.revisions.get(command.revision);
        if (revision === undefined) return { status: "rejected", code: "revisionMissing" };
        if (this.activeRevision === command.revision && this.epoch === command.nextEpoch) {
          return { status: "duplicate" };
        }
        const from = this.epoch;
        // The restored content is the new epoch's base, so it is stamped into it. Leaving it in the
        // old epoch would make the field materialize as empty: its own history would read as stale.
        this.applied = revision.applied.map((group) => ({ ...group, epoch: command.nextEpoch }));
        const depended = new Set(this.applied.flatMap((group) => group.dependencyGroupIds));
        this.restoreFrontier = this.applied
          .map((group) => group.id)
          .filter((id) => !depended.has(id));
        this.epoch = command.nextEpoch;
        this.activeRevision = command.revision;
        // Everything still waiting was authored against a history the field no longer has. The
        // settlements stay: an answer already given was true when it was given.
        for (const [id, group] of this.pending) {
          if (group.epoch !== this.epoch) this.pending.delete(id);
        }
        return { status: "restored", from, to: this.epoch };
      }
    }
  }

  /**
   * Reopen the store.
   *
   * Pending groups survive, because they are durable arrivals rather than in-flight work: dropping
   * them would lose groups whose dependencies land after the restart, and the peer that sent them
   * has no reason to send them again.
   */
  /** Every group the given ids causally require, themselves included. */
  private closure(ids: readonly string[]): Set<string> {
    const reached = new Set<string>();
    const visit = (id: string): void => {
      if (reached.has(id)) return;
      const group = this.applied.find((each) => each.id === id);
      if (group === undefined) return;
      reached.add(id);
      for (const dependency of group.dependencyGroupIds) visit(dependency);
    };
    for (const id of ids) visit(id);
    return reached;
  }

  private reachable(ids: readonly string[]): boolean {
    return ids.every((id) => this.applied.some((group) => group.id === id));
  }

  private dominates(ahead: readonly string[], behind: readonly string[]): boolean {
    const reached = this.closure(ahead);
    return (
      this.closure(behind).size <= reached.size &&
      [...this.closure(behind)].every((id) => reached.has(id))
    );
  }

  /**
   * What a collection through this cut must keep.
   *
   * Anchors, revisions, and replicas still behind the cut are explicit owners: something names the
   * state they need. Visibility is different — every applied group's visibility fact is retained
   * for the field's whole lineage, because nothing can prove that a peer will not later author a
   * control naming it, and a control over a group whose visibility was collected would have nothing
   * to say (`law:crdt-v1-no-session-retirement`).
   */
  private retentionRoots(through: readonly string[]): readonly string[] {
    const cut = this.closure(through);
    const roots = [
      ...[...this.anchors.keys()].map((anchor) => `anchor:${anchor}`),
      ...[...this.frontiers.entries()]
        .filter(([, frontier]) => {
          const reached = this.closure(frontier);
          return [...cut].some((id) => !reached.has(id));
        })
        .map(([replica]) => `replica:${replica}`),
      ...[...this.revisions.keys()].map((revision) => `revision:${revision}`),
      ...this.applied.map((group) => `visibility:${group.id}`),
    ];
    return roots.sort();
  }

  /**
   * The groups this field is still holding.
   *
   * Observable because it is durable: a field that kept every group a restore had stranded would
   * grow without bound, holding work that can never become applicable in an epoch that no longer
   * exists.
   */
  get held(): readonly string[] {
    return [...this.pending.keys()].sort();
  }

  reopen(): void {
    // Nothing to do — every field above is durable. The method exists so a fixture's reopen step
    // is executed rather than skipped, which is what makes that claim testable.
  }

  async observe(): Promise<Record<string, unknown>> {
    const scenario: Scenario = {
      epoch: this.epoch,
      containers: this.containers,
      groups: this.applied,
    };
    return materialize(
      scenario,
      this.applied.map((group) => group.id),
    );
  }
}
