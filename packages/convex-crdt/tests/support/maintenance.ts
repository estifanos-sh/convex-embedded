import {
  FORMAT_V1,
  parseGroup,
  parseScenario,
  type Container,
  type DeliveryOutcome,
  type Group,
  type RejectionCode,
  type TransitionAttempt,
} from "../../src/protocol.js";

export const MAINTENANCE_TRANSITION_FORMAT_V1 = "convex-crdt-maintenance-transition/v1" as const;

export type Frontier = string[];

export type MaintenanceCommand =
  | { kind: "checkpoint"; id: string; through: Frontier }
  | {
      kind: "replicaAdvance";
      replica: string;
      epoch: string;
      checkpoint: string;
      frontier: Frontier;
    }
  | { kind: "revisionCreate"; revision: string }
  | { kind: "revisionRemove"; revision: string }
  | {
      kind: "anchorCreate";
      anchor: string;
      containerId: string;
      token: string;
      side: "before" | "after";
    }
  | { kind: "anchorRemove"; anchor: string }
  | { kind: "collect"; checkpoint: string; through: Frontier }
  | { kind: "restore"; revision: string; nextEpoch: string };

export type MaintenanceRejectionCode =
  | RejectionCode
  | "anchorUnavailable"
  | "checkpointMissing"
  | "frontierUnavailable"
  | "frontierRegression"
  | "revisionActive"
  | "revisionMissing";

export type MaintenanceDeliveryOutcome =
  | Exclude<DeliveryOutcome, { status: "rejected" } | { status: "duplicate" }>
  | { status: "rejected"; code: MaintenanceRejectionCode }
  | {
      status: "duplicate";
      settlement: "applied" | "rejected";
      code?: MaintenanceRejectionCode;
    };

export type MaintenanceOutcome =
  | { status: "applied" }
  | { status: "duplicate" }
  | { status: "collected"; retained: string[] }
  | { status: "restored"; from: string; to: string }
  | { status: "rejected"; code: MaintenanceRejectionCode };

export type MaintenanceStep =
  | { type: "deliver"; attempt: string; expected: MaintenanceDeliveryOutcome }
  | { type: "observe"; expected: Record<string, unknown> }
  | { type: "reopen" }
  | { type: "maintain"; command: MaintenanceCommand; expected: MaintenanceOutcome };

export interface MaintenanceScenario {
  format: typeof MAINTENANCE_TRANSITION_FORMAT_V1;
  laws: string[];
  name: string;
  initialEpoch: string;
  containers: Container[];
  attempts: TransitionAttempt[];
  steps: MaintenanceStep[];
}

const UNSIGNED = /^(0|[1-9][0-9]*)$/;
const GROUP_ID = /^[^:]+:(0|[1-9][0-9]*)$/;
const ANCHOR_TOKEN = /^[^:]+:(0|[1-9][0-9]*):(0|[1-9][0-9]*)(?:\/(0|[1-9][0-9]*))?$/;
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

function record(value: unknown, path: string): Record<string, unknown> {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new TypeError(path + " must be an object");
  }
  return value as Record<string, unknown>;
}

function exact(value: Record<string, unknown>, keys: readonly string[], path: string): void {
  const allowed = new Set(keys);
  for (const key of Object.keys(value)) {
    if (!allowed.has(key)) throw new TypeError(path + "." + key + " is not allowed");
  }
  for (const key of keys) {
    if (!(key in value)) throw new TypeError(path + "." + key + " is required but absent");
  }
}

function text(value: unknown, path: string): string {
  if (typeof value !== "string") throw new TypeError(path + " must be a string");
  if (value.length === 0) throw new TypeError(path + " must not be empty");
  if (/[\uD800-\uDFFF]/u.test(value)) {
    throw new TypeError(path + " contains an unpaired surrogate");
  }
  return value;
}

function matching(value: unknown, pattern: RegExp, path: string): string {
  const result = text(value, path);
  if (!pattern.test(result)) throw new TypeError(path + " is not canonical");
  return result;
}

function list<T>(value: unknown, path: string, parse: (item: unknown, path: string) => T): T[] {
  if (!Array.isArray(value)) throw new TypeError(path + " must be an array");
  return value.map((item, index) => parse(item, path + "[" + index + "]"));
}

function uniqueSorted(values: string[], path: string): string[] {
  if (new Set(values).size !== values.length) {
    throw new TypeError(path + " must contain unique values");
  }
  for (let index = 1; index < values.length; index += 1) {
    if (compareUtf8(values[index - 1]!, values[index]!) >= 0) {
      throw new TypeError(path + " must be sorted by UTF-8 bytes");
    }
  }
  return values;
}

function frontier(value: unknown, path: string): Frontier {
  return uniqueSorted(
    list(value, path, (item, itemPath) => matching(item, GROUP_ID, itemPath)),
    path,
  );
}

function rejectionCode(value: unknown, path: string): MaintenanceRejectionCode {
  const code = text(value, path);
  if (
    code !== "identityConflict" &&
    code !== "staleEpoch" &&
    code !== "anchorUnavailable" &&
    code !== "checkpointMissing" &&
    code !== "frontierUnavailable" &&
    code !== "frontierRegression" &&
    code !== "revisionActive" &&
    code !== "revisionMissing"
  ) {
    throw new TypeError(path + " is unknown");
  }
  return code;
}

function deliveryOutcome(value: unknown, path: string): MaintenanceDeliveryOutcome {
  const outcome = record(value, path);
  const status = text(outcome.status, path + ".status");
  if (status === "applied") {
    exact(outcome, ["status", "activated"], path);
    return {
      status,
      activated: uniqueSorted(
        list(outcome.activated, path + ".activated", (item, itemPath) =>
          matching(item, GROUP_ID, itemPath),
        ),
        path + ".activated",
      ),
    };
  }
  if (status === "pending") {
    exact(outcome, ["status"], path);
    return { status };
  }
  if (status === "rejected") {
    exact(outcome, ["status", "code"], path);
    return { status, code: rejectionCode(outcome.code, path + ".code") };
  }
  if (status === "duplicate") {
    const settlement = text(outcome.settlement, path + ".settlement");
    if (settlement === "applied") {
      exact(outcome, ["status", "settlement"], path);
      return { status, settlement };
    }
    if (settlement === "rejected") {
      exact(outcome, ["status", "settlement", "code"], path);
      return {
        status,
        settlement,
        code: rejectionCode(outcome.code, path + ".code"),
      };
    }
    throw new TypeError(path + ".settlement is unknown");
  }
  throw new TypeError(path + ".status is unknown");
}

function maintenanceOutcome(value: unknown, path: string): MaintenanceOutcome {
  const outcome = record(value, path);
  const status = text(outcome.status, path + ".status");
  if (status === "applied" || status === "duplicate") {
    exact(outcome, ["status"], path);
    return { status };
  }
  if (status === "collected") {
    exact(outcome, ["status", "retained"], path);
    return {
      status,
      retained: uniqueSorted(list(outcome.retained, path + ".retained", text), path + ".retained"),
    };
  }
  if (status === "restored") {
    exact(outcome, ["status", "from", "to"], path);
    return {
      status,
      from: matching(outcome.from, UNSIGNED, path + ".from"),
      to: matching(outcome.to, UNSIGNED, path + ".to"),
    };
  }
  if (status === "rejected") {
    exact(outcome, ["status", "code"], path);
    return { status, code: rejectionCode(outcome.code, path + ".code") };
  }
  throw new TypeError(path + ".status is unknown");
}

function command(value: unknown, path: string): MaintenanceCommand {
  const input = record(value, path);
  const kind = text(input.kind, path + ".kind");
  if (kind === "checkpoint") {
    exact(input, ["kind", "id", "through"], path);
    return {
      kind,
      id: text(input.id, path + ".id"),
      through: frontier(input.through, path + ".through"),
    };
  }
  if (kind === "replicaAdvance") {
    exact(input, ["kind", "replica", "epoch", "checkpoint", "frontier"], path);
    return {
      kind,
      replica: text(input.replica, path + ".replica"),
      epoch: matching(input.epoch, UNSIGNED, path + ".epoch"),
      checkpoint: text(input.checkpoint, path + ".checkpoint"),
      frontier: frontier(input.frontier, path + ".frontier"),
    };
  }
  if (kind === "revisionCreate" || kind === "revisionRemove") {
    exact(input, ["kind", "revision"], path);
    return { kind, revision: text(input.revision, path + ".revision") };
  }
  if (kind === "anchorCreate") {
    exact(input, ["kind", "anchor", "containerId", "token", "side"], path);
    const side = text(input.side, path + ".side");
    if (side !== "before" && side !== "after") throw new TypeError(path + ".side is unknown");
    return {
      kind,
      anchor: text(input.anchor, path + ".anchor"),
      containerId: text(input.containerId, path + ".containerId"),
      token: matching(input.token, ANCHOR_TOKEN, path + ".token"),
      side,
    };
  }
  if (kind === "anchorRemove") {
    exact(input, ["kind", "anchor"], path);
    return { kind, anchor: text(input.anchor, path + ".anchor") };
  }
  if (kind === "collect") {
    exact(input, ["kind", "checkpoint", "through"], path);
    return {
      kind,
      checkpoint: text(input.checkpoint, path + ".checkpoint"),
      through: frontier(input.through, path + ".through"),
    };
  }
  if (kind === "restore") {
    exact(input, ["kind", "revision", "nextEpoch"], path);
    return {
      kind,
      revision: text(input.revision, path + ".revision"),
      nextEpoch: matching(input.nextEpoch, UNSIGNED, path + ".nextEpoch"),
    };
  }
  throw new TypeError(path + ".kind is unknown");
}

function reaches(groups: ReadonlyMap<string, Group>, from: string, groupId: string): boolean {
  const pending = [from];
  const visited = new Set<string>();
  while (pending.length > 0) {
    const id = pending.pop()!;
    if (id === groupId) return true;
    if (visited.has(id)) continue;
    visited.add(id);
    const group = groups.get(id);
    if (group !== undefined) pending.push(...group.dependencyGroupIds);
  }
  return false;
}

function validateAcyclic(groups: ReadonlyMap<string, Group>): void {
  const finished = new Set<string>();
  for (const start of groups.keys()) {
    if (finished.has(start)) continue;
    const active = new Set<string>();
    const stack: { id: string; expanded: boolean }[] = [{ id: start, expanded: false }];
    while (stack.length > 0) {
      const current = stack.pop()!;
      if (current.expanded) {
        active.delete(current.id);
        finished.add(current.id);
        continue;
      }
      if (finished.has(current.id)) continue;
      if (active.has(current.id)) {
        throw new TypeError("maintenance groups contain a causal cycle");
      }
      active.add(current.id);
      stack.push({ id: current.id, expanded: true });
      const group = groups.get(current.id);
      if (group === undefined) continue;
      for (const dependency of group.dependencyGroupIds) {
        if (groups.has(dependency)) stack.push({ id: dependency, expanded: false });
      }
    }
  }
}

function validateFrontiers(scenario: MaintenanceScenario): void {
  const groups = new Map<string, Group>();
  for (const attempt of scenario.attempts) {
    if (!groups.has(attempt.group.id)) groups.set(attempt.group.id, attempt.group);
  }
  validateAcyclic(groups);
  const frontiers: Frontier[] = [];
  for (const step of scenario.steps) {
    if (step.type !== "maintain") continue;
    if (step.command.kind === "checkpoint" || step.command.kind === "collect") {
      frontiers.push(step.command.through);
    } else if (step.command.kind === "replicaAdvance") {
      frontiers.push(step.command.frontier);
    }
  }
  for (const current of frontiers) {
    for (const id of current) {
      if (!groups.has(id)) throw new TypeError("maintenance frontier names unknown group " + id);
    }
    for (let left = 0; left < current.length; left += 1) {
      for (let right = left + 1; right < current.length; right += 1) {
        if (
          reaches(groups, current[left]!, current[right]!) ||
          reaches(groups, current[right]!, current[left]!)
        ) {
          throw new TypeError("maintenance frontier must be a causal antichain");
        }
      }
    }
  }
}

function validateInitialEpochAttempts(scenario: MaintenanceScenario): void {
  const initial = scenario.attempts.filter(({ group }) => group.epoch === scenario.initialEpoch);
  const firstById = new Map<string, Group>();
  for (const attempt of initial) {
    if (!firstById.has(attempt.group.id)) firstById.set(attempt.group.id, attempt.group);
  }
  for (const attempt of initial) {
    const groups = new Map(firstById);
    groups.set(attempt.group.id, attempt.group);
    parseScenario({
      format: FORMAT_V1,
      law: scenario.laws[0] ?? "maintenance",
      name: scenario.name,
      epoch: scenario.initialEpoch,
      containers: scenario.containers,
      groups: [...groups.values()],
      deliveries: [],
      expected: {},
    });
  }
}

export function parseMaintenanceScenario(value: unknown): MaintenanceScenario {
  const input = record(value, "maintenance");
  exact(
    input,
    ["format", "laws", "name", "initialEpoch", "containers", "attempts", "steps"],
    "maintenance",
  );
  if (input.format !== MAINTENANCE_TRANSITION_FORMAT_V1) {
    throw new TypeError("maintenance.format is unsupported");
  }
  const containers = list(input.containers, "maintenance.containers", (item, path) => {
    const containerId = record(item, path);
    exact(containerId, ["id", "kind"], path);
    return parseScenario({
      format: FORMAT_V1,
      law: "maintenance.containerId",
      name: "maintenance containerId",
      epoch: "0",
      containers: [containerId],
      groups: [],
      deliveries: [],
      expected: {},
    }).containers[0]!;
  });
  if (containers.length !== 1) {
    throw new TypeError("maintenance.containers must contain exactly one root");
  }
  if (new Set(containers.map(({ id }) => id)).size !== containers.length) {
    throw new TypeError("maintenance.containers contains duplicate ids");
  }
  const attempts = list(input.attempts, "maintenance.attempts", (item, path) => {
    const attempt = record(item, path);
    exact(attempt, ["id", "group"], path);
    return {
      id: text(attempt.id, path + ".id"),
      group: parseGroup(attempt.group, path + ".group"),
    };
  });
  if (new Set(attempts.map(({ id }) => id)).size !== attempts.length) {
    throw new TypeError("maintenance.attempts contains duplicate ids");
  }
  const steps = list(input.steps, "maintenance.steps", (item, path): MaintenanceStep => {
    const step = record(item, path);
    const type = text(step.type, path + ".type");
    if (type === "deliver") {
      exact(step, ["type", "attempt", "expected"], path);
      return {
        type,
        attempt: text(step.attempt, path + ".attempt"),
        expected: deliveryOutcome(step.expected, path + ".expected"),
      };
    }
    if (type === "observe") {
      exact(step, ["type", "expected"], path);
      return { type, expected: record(step.expected, path + ".expected") };
    }
    if (type === "reopen") {
      exact(step, ["type"], path);
      return { type };
    }
    if (type === "maintain") {
      exact(step, ["type", "command", "expected"], path);
      return {
        type,
        command: command(step.command, path + ".command"),
        expected: maintenanceOutcome(step.expected, path + ".expected"),
      };
    }
    throw new TypeError(path + ".type is unknown");
  });
  const laws = list(input.laws, "maintenance.laws", text);
  if (new Set(laws).size !== laws.length) {
    throw new TypeError("maintenance.laws must contain unique values");
  }
  const scenario: MaintenanceScenario = {
    format: MAINTENANCE_TRANSITION_FORMAT_V1,
    laws,
    name: text(input.name, "maintenance.name"),
    initialEpoch: matching(input.initialEpoch, UNSIGNED, "maintenance.initialEpoch"),
    containers,
    attempts,
    steps,
  };
  const attemptIds = new Set(attempts.map(({ id }) => id));
  for (const step of steps) {
    if (step.type === "deliver" && !attemptIds.has(step.attempt)) {
      throw new TypeError("maintenance step names unknown attempt " + step.attempt);
    }
  }
  validateInitialEpochAttempts(scenario);
  validateFrontiers(scenario);
  return scenario;
}
