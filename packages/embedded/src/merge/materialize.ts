import type { MergeScalar } from "./model.js";
import type { Observation } from "./state.js";
import { EmbeddedInvariantError } from "../lib/error";

/** Every active container's observation, keyed by container id. */
export type ObservationTable = Readonly<Record<string, Observation>>;

export type TreeNode<Value> = {
  readonly id: string;
  readonly value: Value;
  readonly children: readonly TreeNode<Value>[];
};

/** Nodes as a forest, built bottom-up without recursion so a deep tree cannot overflow the stack. */
export function forest<Node, Value>(
  roots: readonly Node[],
  id: (node: Node) => string,
  branches: (node: Node) => readonly Node[],
  value: (node: Node) => Value,
): TreeNode<Value>[] {
  const built = new Map<string, TreeNode<Value>>();
  const node = (key: string): TreeNode<Value> => {
    const found = built.get(key);
    if (found === undefined) throw new EmbeddedInvariantError(`tree node ${key} was never built`);
    return found;
  };
  const pending: { node: Node; branches?: readonly Node[] }[] = roots
    .map((node) => ({ node }))
    .reverse();
  for (let step = pending.pop(); step !== undefined; step = pending.pop()) {
    if (step.branches === undefined) {
      const found = branches(step.node);
      pending.push({ node: step.node, branches: found });
      for (const child of found.toReversed()) pending.push({ node: child });
      continue;
    }
    built.set(id(step.node), {
      id: id(step.node),
      value: value(step.node),
      children: step.branches.map((child) => node(id(child))),
    });
  }
  return roots.map((root) => node(id(root)));
}

const assignOwn = (object: Record<string, unknown>, key: string, value: unknown): void => {
  Object.defineProperty(object, key, {
    value,
    enumerable: true,
    configurable: true,
    writable: true,
  });
};

/**
 * The deepest a field's value may nest: a row verifies as a Convex value of at most sixteen
 * levels, and the field sits one level inside its row, so the field's own value counts from one.
 * Admission refuses a group that would nest a container or a value past it; a render past it (a
 * tree grown deep by later moves, or history admitted before the law) is inert rather than an
 * invalid value.
 */
export const FIELD_DEPTH = 16;

/**
 * Why a container reference renders as `null`: the groups that produced it are admitted, so a read
 * renders the rest of the field instead of refusing it. `crates/storage/src/field/project.rs`
 * gives the same reason for the same reference. `limitExceeded` names the container whose render
 * would have nested past {@link FIELD_DEPTH}.
 */
export type InertReason = "unknownReference" | "ownershipCycle" | "limitExceeded";

/** One container reference a projection rendered as `null`, and why. */
export interface InertReference {
  readonly containerId: string;
  readonly reason: InertReason;
}

/** The references a walk rendered inert, first met first, and the keys of those it holds. */
interface Recorded {
  readonly list: InertReference[];
  readonly seen: Set<string>;
}

/** Every active container's observation, resolved into the values an application reads. */
export class Materialized {
  readonly table: ObservationTable;

  constructor(table: ObservationTable) {
    this.table = table;
  }

  has(id: string): boolean {
    return id in this.table;
  }

  text(id: string): Extract<Observation, { kind: "text" }> | undefined {
    const view = this.table[id];
    return view?.kind === "text" ? view : undefined;
  }

  /** One container's observation, resolved into the value an application reads. */
  project(id: string): unknown {
    return this.#container(id, [], 1, { list: [], seen: new Set() });
  }

  /** Every reference `project(id)` renders as `null`, each once, in the order the walk meets it. */
  inert(id: string): readonly InertReference[] {
    const inert: Recorded = { list: [], seen: new Set() };
    this.#container(id, [], 1, inert);
    return inert.list;
  }

  /** `containerId` renders as `null` for `reason`, recorded once. */
  #inert(inert: Recorded, containerId: string, reason: InertReason): null {
    const key = `${reason} ${containerId}`;
    if (!inert.seen.has(key)) {
      inert.seen.add(key);
      inert.list.push(Object.freeze({ containerId, reason }));
    }
    return null;
  }

  /** `id` rendered at `depth`, the nesting level its own array or object would take. */
  #container(id: string, path: readonly string[], depth: number, inert: Recorded): unknown {
    const view = this.table[id];
    if (view === undefined) return this.#inert(inert, id, "unknownReference");
    if (path.includes(id)) return this.#inert(inert, id, "ownershipCycle");
    const nests =
      view.kind === "map" ||
      view.kind === "set" ||
      view.kind === "sequence" ||
      view.kind === "tree";
    if (nests && depth > FIELD_DEPTH) return this.#inert(inert, id, "limitExceeded");
    const owners = [...path, id];
    switch (view.kind) {
      case "text":
        return view.text;
      case "count":
        return Number(view.value);
      case "cell":
        return view.assigned ? this.#scalar(view.value, owners, depth, inert) : null;
      case "set":
        return view.values.map((value) => this.#scalar(value, owners, depth + 1, inert));
      case "map": {
        const object: Record<string, unknown> = {};
        for (const entry of view.entries) {
          assignOwn(object, entry.key, this.#scalar(entry.value, owners, depth + 1, inert));
        }
        return object;
      }
      case "sequence":
        return view.elements.map(({ value }) => this.#scalar(value, owners, depth + 1, inert));
      case "tree":
        return this.#nodes(view.roots, id, owners, depth + 1, inert);
    }
  }

  /**
   * Tree nodes as `{ id, value, children }` objects at `depth`. A node renders only while its own
   * `children` array fits under {@link FIELD_DEPTH} too, empty or not; past that it is inert.
   */
  #nodes(
    nodes: readonly TreeNode<MergeScalar>[],
    tree: string,
    owners: readonly string[],
    depth: number,
    inert: Recorded,
  ): unknown[] {
    return nodes.map((node) =>
      depth + 1 > FIELD_DEPTH
        ? this.#inert(inert, tree, "limitExceeded")
        : {
            id: node.id,
            value: this.#scalar(node.value, owners, depth + 1, inert),
            children: this.#nodes(node.children, tree, owners, depth + 2, inert),
          },
    );
  }

  /**
   * One merged scalar as plain JSON, with a container reference replaced by what it names.
   *
   * Dispatch is on the referenced observation's own kind. The reference kind is consistency
   * metadata resolved from its container creation, while the observation is the projection source.
   */
  #scalar(value: MergeScalar, path: readonly string[], depth: number, inert: Recorded): unknown {
    switch (value.type) {
      case "container":
        return this.#container(value.containerId, path, depth, inert);
      case "array":
        if (depth > FIELD_DEPTH) return this.#inert(inert, path.at(-1) ?? "", "limitExceeded");
        return value.items.map((item) => this.#scalar(item, path, depth + 1, inert));
      case "object": {
        if (depth > FIELD_DEPTH) return this.#inert(inert, path.at(-1) ?? "", "limitExceeded");
        const object: Record<string, unknown> = {};
        for (const entry of value.entries) {
          assignOwn(object, entry.key, this.#scalar(entry.value, path, depth + 1, inert));
        }
        return object;
      }
      case "null":
        return null;
      case "boolean":
      case "string":
        return value.value;
      case "integer":
        return Number(value.value);
      case "float": {
        const view = new DataView(new ArrayBuffer(8));
        view.setBigUint64(0, BigInt(`0x${value.bits}`), false);
        return view.getFloat64(0, false);
      }
      case "bytes":
        // Bytes have no plain rendering; they cross as themselves, which is what the client's own
        // reader does with them.
        return value;
    }
  }
}
