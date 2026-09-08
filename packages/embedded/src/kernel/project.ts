/**
 * The application value one materialized observation table reads as.
 *
 * `materialize` emits a flat table: one observation per active container, and a container published
 * inside another crosses as a reference scalar sitting beside its own observation rather than
 * inside it. That table is the merge answer; it is not a document. This is where the two are
 * joined, by resolving each reference against the table and inlining what it names.
 *
 * Its own module rather than a private helper of the hosted component, because the client-side
 * document reads the same table through the same kernel and has to reach the same value. A second
 * copy of this walk would be a second answer to what a nested container renders as, and the two
 * would only be found to disagree once a document had already been written under both.
 */

import type { CrdtScalar } from "./merge.js";
import { refuse } from "./value.js";

/** Every active container's observation, keyed by container id. */
export type ObservationTable = Readonly<Record<string, unknown>>;

/**
 * The owner-path bound of `law:crdt-container-ref`, read from the other end.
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
        ? scalar(table, assigned as CrdtScalar, owners)
        : null;
    }
    case "set": {
      const values = view["values"];
      return Array.isArray(values)
        ? values.map((value) => scalar(table, value as CrdtScalar, owners))
        : [];
    }
    case "map": {
      const entries = view["entries"];
      const object: Record<string, unknown> = {};
      if (!Array.isArray(entries)) return object;
      for (const entry of entries as { key?: unknown; value?: CrdtScalar }[]) {
        if (typeof entry.key !== "string") continue;
        object[entry.key] = entry.value === undefined ? null : scalar(table, entry.value, owners);
      }
      return object;
    }
    case "sequence":
    case "tree":
      // The engine the runtime lane reads through refuses these outright, so rendering one here
      // would offer a document shape no peer can actually merge.
      return refuse("unsupportedKind");
    default:
      return refuse("unknownReference");
  }
};

/**
 * One merged scalar as plain JSON, with a container reference replaced by what it names.
 *
 * Dispatch is on the referenced observation's own kind, never on the reference's `kind` field: both
 * frame decoders write `text` there for every reference, including one to a map, because the kind
 * belongs to the container rather than to each use of it.
 */
const scalar = (table: ObservationTable, value: CrdtScalar, path: readonly string[]): unknown => {
  switch (value.type) {
    case "container":
      return container(table, value.containerId, path);
    case "array":
      return value.items.map((item) => scalar(table, item, path));
    case "object": {
      const object: Record<string, unknown> = {};
      for (const entry of value.entries) object[entry.key] = scalar(table, entry.value, path);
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
