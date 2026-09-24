/**
 * The canonical authorization summary of one field update: what it touches, derived from the
 * same decoded frames admission judges, so a rule reading it can never be told one thing while
 * another is applied. It reads no history and trusts no declared intent.
 */

import { Update, type Frame } from "./frame.js";
import { hex } from "./identity.js";
import {
  CONTAINER_KINDS,
  type AuthoredOperation,
  type ContainerKind,
  type OperationType,
} from "./operation.js";
import type { RequirementSelector } from "./requirement.js";

/** One container the update writes: `""` is the field's root; any other value is opaque. */
export interface SummaryContainer {
  readonly container: string;
  readonly kind: ContainerKind;
  /** Whether this update creates it. */
  readonly created: boolean;
}

export interface SummaryOperation {
  readonly type: OperationType;
  readonly count: number;
}

export interface SummaryRequirement {
  readonly container: string;
  readonly selector: RequirementSelector["kind"];
}

export interface Summary {
  readonly epoch: bigint;
  /** The update's encoded length. */
  readonly bytes: number;
  readonly groups: number;
  /** Text scalars the update inserts. */
  readonly scalars: number;
  readonly containers: readonly SummaryContainer[];
  readonly operations: readonly SummaryOperation[];
  /** Existing elements, nodes, placements, and text insertions the update names, each once. */
  readonly references: readonly string[];
  readonly requirements: readonly SummaryRequirement[];
}

const IMPLIED: Readonly<Partial<Record<OperationType, ContainerKind>>> = {
  cellAssign: "cell",
  countAdd: "count",
  setAdd: "set",
  setRetract: "set",
  mapAssign: "map",
  mapRetract: "map",
  sequenceInsert: "sequence",
  sequenceMove: "sequence",
  sequenceRetract: "sequence",
  textInsert: "text",
  textRetract: "text",
  textMarkAssign: "text",
  textMarkRetract: "text",
  treeInsert: "tree",
  treeMove: "tree",
  treeRetract: "tree",
};

const OPERATION_BYTES = 25;
const utf8 = new TextDecoder();
const byText = (left: string, right: string) => (left < right ? -1 : left > right ? 1 : 0);

/** The identities an operation names beyond its own container: scalars by their insertion. */
const named = (operation: AuthoredOperation): readonly Uint8Array[] => {
  switch (operation.type) {
    case "sequenceInsert":
    case "textInsert":
      return operation.after === null ? [] : [operation.after.subarray(0, OPERATION_BYTES)];
    case "sequenceMove":
      return operation.after === null
        ? [operation.elementId]
        : [operation.elementId, operation.after];
    case "sequenceRetract":
      return [operation.elementId];
    case "textRetract":
    case "textMarkAssign":
    case "textMarkRetract":
      return operation.scalarIds.map((scalar) => scalar.subarray(0, OPERATION_BYTES));
    case "treeInsert":
      return [operation.parent, operation.after].filter((id) => id !== null);
    case "treeMove":
      return [operation.nodeId, operation.parent, operation.after].filter((id) => id !== null);
    case "treeRetract":
      return [operation.nodeId];
    case "groupVisibilityAssign":
      return [operation.groupId];
    default:
      return [];
  }
};

const summarize = (frames: readonly Frame[], bytes: number): Summary | undefined => {
  const epoch = frames[0]?.epoch;
  if (epoch === undefined || frames.length > Summary.MAX_GROUPS) return undefined;
  const containers = new Map<string, SummaryContainer>();
  const counts = new Map<OperationType, number>();
  const references = new Set<string>();
  const requirements = new Map<string, SummaryRequirement>();
  let scalars = 0;
  for (const frame of frames) {
    if (frame.epoch !== epoch) return undefined;
    for (const [ordinal, operation] of frame.operations.entries()) {
      counts.set(operation.type, (counts.get(operation.type) ?? 0) + 1);
      if (operation.type === "containerCreate") {
        const kind = CONTAINER_KINDS[operation.kind];
        if (kind === undefined) return undefined;
        const id = hex(frame.groupId) + ordinal.toString(16).padStart(2, "0");
        containers.set(id, Object.freeze({ container: id, kind, created: true }));
      } else if ("address" in operation) {
        const kind = IMPLIED[operation.type];
        const id = operation.address === null ? "" : hex(operation.address);
        if (kind !== undefined && !containers.has(id)) {
          containers.set(id, Object.freeze({ container: id, kind, created: false }));
        }
      }
      if (operation.type === "textInsert") scalars += [...utf8.decode(operation.text)].length;
      for (const id of named(operation)) references.add(hex(id));
    }
    for (const requirement of frame.requirements) {
      const container = requirement.address === null ? "" : hex(requirement.address);
      const entry = Object.freeze({ container, selector: requirement.selector.kind });
      requirements.set(`${container}/${entry.selector}`, entry);
    }
    if (containers.size > Summary.MAX_CONTAINERS || references.size > Summary.MAX_REFERENCES) {
      return undefined;
    }
  }
  return Object.freeze({
    epoch,
    bytes,
    groups: frames.length,
    scalars,
    containers: Object.freeze(
      [...containers.values()].toSorted((left, right) => byText(left.container, right.container)),
    ),
    operations: Object.freeze(
      [...counts]
        .toSorted(([left], [right]) => byText(left, right))
        .map(([type, count]) => Object.freeze({ type, count })),
    ),
    references: Object.freeze([...references].toSorted(byText)),
    requirements: Object.freeze(
      [...requirements.values()].toSorted((left, right) =>
        byText(`${left.container}/${left.selector}`, `${right.container}/${right.selector}`),
      ),
    ),
  });
};

export const Summary = {
  MAX_BYTES: 1 << 20,
  MAX_GROUPS: 1_024,
  MAX_CONTAINERS: 1_024,
  MAX_REFERENCES: 4_096,

  /**
   * The summary of one update, or `undefined` when the bytes are no canonical update, mix
   * epochs, or exceed a bound. The same bytes give an equal summary on every path.
   */
  decode(update: ArrayBuffer): Summary | undefined {
    if (update.byteLength === 0 || update.byteLength > Summary.MAX_BYTES) return undefined;
    let frames: readonly Frame[];
    try {
      frames = Update.frames(Update.decode(new Uint8Array(update)));
    } catch {
      return undefined;
    }
    return summarize(frames, update.byteLength);
  },
};
