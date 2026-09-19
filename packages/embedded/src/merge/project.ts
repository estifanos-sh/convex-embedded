import type { MergeScalar } from "./engine.js";
import { buildTree } from "./tree.js";
import { refuse } from "./value.js";

/** Every active container's observation, keyed by container id. */
export type ObservationTable = Readonly<Record<string, unknown>>;

type ObservedSequenceElement = { readonly value: MergeScalar };
type ObservedTreeNode = {
  readonly id: string;
  readonly value: MergeScalar;
  readonly children: readonly ObservedTreeNode[];
};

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

/** One container's observation, resolved into the value an application reads. */
export const projectContainer = (table: ObservationTable, id: string): unknown =>
  container(table, id, []);

const container = (table: ObservationTable, id: string, path: readonly string[]): unknown => {
  // Ownership is a forest — a fresh reference may be published exactly once — so a cycle is a table
  // that broke that rule, and it is refused rather than walked until the depth bound catches it.
  if (path.includes(id)) refuse("ownershipCycle");
  if (path.length > OWNER_PATH_LIMIT) refuse("limitExceeded");
  const observed = table[id];
  if (typeof observed !== "object" || observed === null) refuse("unknownReference");
  const view = observed as Record<string, unknown>;
  const owners = [...path, id];
  switch (view["kind"]) {
    case "text":
      return typeof view["text"] === "string" ? view["text"] : "";
    case "count":
      return Number(view["value"] ?? "0");
    case "register": {
      const assigned = view["value"];
      return view["assigned"] === true && assigned !== undefined
        ? scalar(table, assigned as MergeScalar, owners)
        : null;
    }
    case "set": {
      const values = view["values"];
      return Array.isArray(values)
        ? values.map((value) => scalar(table, value as MergeScalar, owners))
        : [];
    }
    case "map": {
      const entries = view["entries"];
      const object: Record<string, unknown> = {};
      if (!Array.isArray(entries)) return object;
      for (const entry of entries as { key?: unknown; value?: MergeScalar }[]) {
        if (typeof entry.key !== "string") continue;
        assignOwn(
          object,
          entry.key,
          entry.value === undefined ? null : scalar(table, entry.value, owners),
        );
      }
      return object;
    }
    case "sequence":
      return (view["elements"] as readonly ObservedSequenceElement[]).map(({ value }) =>
        scalar(table, value, owners),
      );
    case "tree": {
      const roots = view["roots"] as readonly ObservedTreeNode[];
      return buildTree(
        roots,
        (node) => node.id,
        (node) => node.children,
        (node) => scalar(table, node.value, owners),
      );
    }
    default:
      return refuse("unknownReference");
  }
};

/**
 * One merged scalar as plain JSON, with a container reference replaced by what it names.
 *
 * Dispatch is on the referenced observation's own kind. The reference kind is consistency
 * metadata resolved from its container creation, while the observation is the projection source.
 */
const scalar = (table: ObservationTable, value: MergeScalar, path: readonly string[]): unknown => {
  const canonical = value as unknown as {
    readonly bits?: string;
    readonly type: string;
    readonly value?: unknown;
  };
  if (canonical.type === "float" && canonical.bits !== undefined) {
    const bytes = new ArrayBuffer(8);
    const view = new DataView(bytes);
    view.setBigUint64(0, BigInt(`0x${canonical.bits}`), false);
    return view.getFloat64(0, false);
  }
  if (canonical.type === "integer") {
    return Number(canonical.value);
  }
  switch (value.type) {
    case "container":
      return container(table, value.containerId, path);
    case "array":
      return value.items.map((item) => scalar(table, item, path));
    case "object": {
      const object: Record<string, unknown> = {};
      for (const entry of value.entries) {
        assignOwn(object, entry.key, scalar(table, entry.value, path));
      }
      return object;
    }
    case "null":
      return null;
    case "boolean":
    case "string":
      return value.value;
    case "bigint":
      return Number(value.value);
    case "number":
      return value.value;
    default:
      // Bytes have no plain rendering; they cross as themselves, which is what the client's own
      // reader does with them.
      return value;
  }
};
