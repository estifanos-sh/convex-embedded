import { ROOT } from "../../merge/frame.js";
import { FIELD_DEPTH } from "../../merge/materialize.js";
import type { Group, MergeScalar, Operation } from "../../merge/model.js";
import { groupOf, ordinalOf, type History } from "./history.js";

/** How one group nests the field's value, read the way a row verifies it. */
export interface Nesting {
  /** The render depth of each container the group creates and publishes. */
  readonly creates: ReadonlyMap<string, number>;
  /** Whether something the group writes would nest past {@link FIELD_DEPTH}. */
  readonly exceeds: boolean;
  /** Whether a container it writes has a depth this history cannot say. */
  readonly unknown: boolean;
}

/** The level a value written by `operation` sits at, below its container rendered at `depth`. */
const item = (operation: Operation, depth: number): number | undefined => {
  switch (operation.type) {
    case "cellAssign":
      return depth;
    case "setAdd":
    case "mapAssign":
    case "sequenceInsert":
      return depth + 1;
    case "treeInsert":
      return depth + 2;
    default:
      return undefined;
  }
};

const written = (operation: Operation): MergeScalar | undefined =>
  item(operation, 0) === undefined || !("value" in operation) ? undefined : operation.value;

/** A reference to a container of this kind renders an array or object where it sits. */
const nests = (value: MergeScalar & { type: "container" }): boolean =>
  value.kind === "map" ||
  value.kind === "set" ||
  value.kind === "sequence" ||
  value.kind === "tree";

/**
 * A container's render depth is fixed when it is created: it is published exactly once, in its
 * creating group, so the depth is where that publication's reference sits. Each create's fact
 * carries it, and a later group reads it by the container's identity alone.
 */
export const Depth = {
  of(group: Group, history: History): Nesting {
    const own = new Map(group.operations.map((operation) => [operation.id, operation]));
    const creates = new Map<string, number>();
    let unknown = false;
    let exceeds = false;
    const offsets = new Map<string, { readonly publisher: Operation; readonly offset: number }>();
    for (const operation of group.operations) {
      const value = written(operation);
      if (value === undefined) continue;
      const walk = (scalar: MergeScalar, offset: number): void => {
        if (scalar.type === "container") {
          if (!offsets.has(scalar.containerId)) {
            offsets.set(scalar.containerId, { publisher: operation, offset });
          }
          return;
        }
        if (scalar.type === "array") for (const each of scalar.items) walk(each, offset + 1);
        if (scalar.type === "object")
          for (const each of scalar.entries) walk(each.value, offset + 1);
      };
      walk(value, 0);
    }
    const resolving = new Set<string>();
    const depth = (container: string): number | undefined => {
      if (container === ROOT) return 1;
      const created = own.get(container);
      if (created?.type === "containerCreate") {
        const known = creates.get(container);
        if (known !== undefined) return known;
        const publication = offsets.get(container);
        if (publication === undefined || resolving.has(container)) return undefined;
        resolving.add(container);
        const base =
          "containerId" in publication.publisher
            ? depth(publication.publisher.containerId)
            : undefined;
        resolving.delete(container);
        const at = base === undefined ? undefined : item(publication.publisher, base);
        if (at === undefined) return undefined;
        creates.set(container, at + publication.offset);
        return at + publication.offset;
      }
      const fact = history.held(groupOf(container))?.known.operations[ordinalOf(container)];
      return fact?.type === "containerCreate" ? fact.depth : undefined;
    };
    for (const operation of group.operations) {
      if (operation.type === "containerCreate") depth(operation.id);
    }
    for (const operation of group.operations) {
      const value = written(operation);
      if (value === undefined || !("containerId" in operation)) continue;
      const base = depth(operation.containerId);
      const at = base === undefined ? undefined : item(operation, base);
      if (at === undefined) {
        unknown = true;
        continue;
      }
      const check = (scalar: MergeScalar, level: number): void => {
        if (scalar.type === "container") {
          if (nests(scalar) && level > FIELD_DEPTH) exceeds = true;
          return;
        }
        if (scalar.type !== "array" && scalar.type !== "object") return;
        if (level > FIELD_DEPTH) {
          exceeds = true;
          return;
        }
        if (scalar.type === "array") for (const each of scalar.items) check(each, level + 1);
        else for (const each of scalar.entries) check(each.value, level + 1);
      };
      check(value, at);
    }
    return { creates, exceeds, unknown };
  },
};
