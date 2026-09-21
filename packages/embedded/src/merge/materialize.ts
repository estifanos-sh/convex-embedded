import type { MergeScalar } from "./model.js";
import { refuse } from "./refusal.js";
import type { Observation } from "./state.js";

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
    if (found === undefined) throw new Error(`tree node ${key} was never built`);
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
 * The owner-path bound of the rule, read from the other end.
 *
 * Authoring rejects a sixty-fifth owner level, so no table a conforming peer produces nests deeper
 * than this. A table that does is not one this reader can render, and stopping is what keeps a
 * malformed one from being answered with an unbounded walk.
 */
const OWNER_PATH_LIMIT = 64;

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
    return this.#container(id, []);
  }

  #container(id: string, path: readonly string[]): unknown {
    // Ownership is a forest — a fresh reference may be published exactly once — so a cycle is a
    // table that broke that rule, and it is refused rather than walked until the depth bound
    // catches it.
    if (path.includes(id)) refuse("ownershipCycle");
    if (path.length > OWNER_PATH_LIMIT) refuse("limitExceeded");
    const view = this.table[id] ?? refuse("unknownReference");
    const owners = [...path, id];
    switch (view.kind) {
      case "text":
        return view.text;
      case "count":
        return Number(view.value);
      case "register":
        return view.assigned ? this.#scalar(view.value, owners) : null;
      case "set":
        return view.values.map((value) => this.#scalar(value, owners));
      case "map": {
        const object: Record<string, unknown> = {};
        for (const entry of view.entries) {
          assignOwn(object, entry.key, this.#scalar(entry.value, owners));
        }
        return object;
      }
      case "sequence":
        return view.elements.map(({ value }) => this.#scalar(value, owners));
      case "tree":
        return forest(
          view.roots,
          (node) => node.id,
          (node) => node.children,
          (node) => this.#scalar(node.value, owners),
        );
    }
  }

  /**
   * One merged scalar as plain JSON, with a container reference replaced by what it names.
   *
   * Dispatch is on the referenced observation's own kind. The reference kind is consistency
   * metadata resolved from its container creation, while the observation is the projection source.
   */
  #scalar(value: MergeScalar, path: readonly string[]): unknown {
    switch (value.type) {
      case "container":
        return this.#container(value.containerId, path);
      case "array":
        return value.items.map((item) => this.#scalar(item, path));
      case "object": {
        const object: Record<string, unknown> = {};
        for (const entry of value.entries) {
          assignOwn(object, entry.key, this.#scalar(entry.value, path));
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
