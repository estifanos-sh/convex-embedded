import type { ContainerRef, ScalarSelector } from "./binding";
import { itemId, ROOT } from "./frame";
import { binary, unbinary, unhex } from "./identity";
import { Hex } from "../lib/digest";
import type { TreeNode } from "./materialize";
import type { MergeScalar } from "./model";
import type { Base, BaseElement, BaseNode } from "./nested";
import type { ContainerKind } from "./operation";
import type { Observation } from "./state";
import { record } from "../lib/record";
import { Token, type Scope } from "./token";

type Ref<K extends ContainerKind = ContainerKind> = ContainerRef<unknown, K>;
type Json = Readonly<Record<string, unknown>>;

/**
 * The base a deployment's document diff reads: the observation of every container at the carried
 * group's cut, the placement each list element renders at, and the mark keys a window carries
 * over an insertion after each scalar of a text, named by the identities the device's own reads
 * name them by, so both sides compile the same group.
 */
export class Structure implements Base {
  constructor(
    private readonly table: Json,
    private readonly placements: Readonly<Record<string, string>>,
    private readonly scope: Scope,
    private readonly keys: Json = {},
  ) {}

  /**
   * A cut's structure as the Convex wire carries it to the application: every id in hex, since a
   * Convex object key holds only printable ASCII.
   */
  static wire(
    this: void,
    table: Readonly<Record<string, Observation>>,
    placements: Readonly<Record<string, string>>,
    carried: Readonly<Record<string, Readonly<Record<string, readonly string[]>>>>,
  ): { table: Json; placements: Json; carried: Json } {
    const id = (named: string): string => Hex.encode(unbinary(named));
    const value = (scalar: MergeScalar): MergeScalar => {
      switch (scalar.type) {
        case "container":
          return { ...scalar, containerId: id(scalar.containerId) };
        case "array":
          return { ...scalar, items: scalar.items.map(value) };
        case "object":
          return {
            ...scalar,
            entries: scalar.entries.map((entry) => ({ ...entry, value: value(entry.value) })),
          };
        default:
          return scalar;
      }
    };
    const node = (each: TreeNode<MergeScalar>): TreeNode<MergeScalar> => ({
      id: id(each.id),
      value: value(each.value),
      children: each.children.map(node),
    });
    const observed = (observation: Observation): Observation => {
      switch (observation.kind) {
        case "cell":
          return observation.assigned
            ? { ...observation, value: value(observation.value) }
            : observation;
        case "map":
          return {
            ...observation,
            entries: observation.entries.map((entry) => ({ ...entry, value: value(entry.value) })),
          };
        case "set":
          return { ...observation, values: observation.values.map(value) };
        case "sequence":
          return {
            ...observation,
            elements: observation.elements.map((element) => ({
              id: id(element.id),
              value: value(element.value),
            })),
          };
        case "text":
          return {
            ...observation,
            scalars: observation.scalars.map(id),
            marks: observation.marks.map((mark) => ({
              ...mark,
              item: id(mark.item),
              value: value(mark.value),
            })),
          };
        case "tree":
          return { ...observation, roots: observation.roots.map(node) };
        default:
          return observation;
      }
    };
    const keyed = <T, U>(entries: Readonly<Record<string, T>>, each: (entry: T) => U) =>
      Object.fromEntries(Object.entries(entries).map(([key, entry]) => [id(key), each(entry)]));
    return {
      table: keyed(table, observed),
      placements: keyed(placements, id),
      carried: keyed(carried, (keys) => keys),
    };
  }

  /**
   * The structure a field's cut carries, under `scope`: its table, each element's placement, and
   * each text's carried mark keys.
   */
  static decode(this: void, structure: unknown, scope: Scope): Structure {
    const carried = record(structure);
    const placements: Record<string, string> = {};
    for (const [element, placement] of Object.entries(record(carried?.["placements"]) ?? {}))
      if (typeof placement === "string") placements[element] = placement;
    return new Structure(
      record(carried?.["table"]) ?? {},
      placements,
      scope,
      record(carried?.["carried"]) ?? {},
    );
  }

  containers(target: Ref<"map"> | null): Promise<ReadonlyMap<string, Ref>> {
    const found = new Map<string, Ref>();
    for (const entry of this.#list(this.#observed(target), "entries")) {
      const key = entry["key"];
      const ref = this.#ref(entry["value"]);
      if (typeof key === "string" && ref !== undefined) found.set(key, ref);
    }
    return Promise.resolve(found);
  }

  elements(target: Ref<"sequence">): Promise<ReadonlyMap<string, BaseElement>> {
    const found = new Map<string, BaseElement>();
    for (const entry of this.#list(this.#observed(target), "elements")) {
      const id = entry["id"];
      const placement = typeof id === "string" ? this.placements[id] : undefined;
      if (typeof id !== "string" || placement === undefined) continue;
      const item = this.#ref(entry["value"]);
      found.set(itemId(binary(raw(id))), {
        element: Token.identity("element", this.scope, raw(id)),
        position: Token.identity("position", this.scope, raw(placement)),
        item: item?.kind === "map" ? (item as Ref<"map">) : undefined,
      });
    }
    return Promise.resolve(found);
  }

  nodes(target: Ref<"tree">): Promise<ReadonlyMap<string, BaseNode>> {
    const found = new Map<string, BaseNode>();
    const pending: { entries: unknown; parent: string | null }[] = [
      { entries: this.#observed(target)?.["roots"], parent: null },
    ];
    for (let level = pending.shift(); level !== undefined; level = pending.shift()) {
      const entries = Array.isArray(level.entries) ? level.entries : [];
      for (const entry of entries) {
        if (entry === null || typeof entry !== "object") continue;
        const { id, value, children } = entry as Json;
        const placement = typeof id === "string" ? this.placements[id] : undefined;
        if (typeof id !== "string" || placement === undefined) continue;
        const item = this.#ref(value);
        found.set(itemId(binary(raw(id))), {
          node: Token.identity("node", this.scope, raw(id)),
          parent: level.parent,
          position: Token.identity("position", this.scope, raw(placement)),
          item: item?.kind === "map" ? (item as Ref<"map">) : undefined,
        });
        pending.push({ entries: children, parent: itemId(binary(raw(id))) });
      }
    }
    return Promise.resolve(found);
  }

  locate(
    target: Ref<"text"> | null,
    indexes: readonly number[],
  ): Promise<ReadonlyMap<number, ScalarSelector<unknown>>> {
    const scalars = this.#observed(target)?.["scalars"];
    const found = new Map<number, ScalarSelector<unknown>>();
    for (const index of indexes) {
      const text = Array.isArray(scalars) ? (scalars[index] as unknown) : undefined;
      const scalar = typeof text === "string" ? spelled(text, 28) : undefined;
      if (scalar === undefined) continue;
      const operationId = Token.identity("operation", this.scope, scalar.subarray(0, 26));
      const scalarOffset = new DataView(scalar.buffer, scalar.byteOffset).getUint16(26);
      found.set(index, Object.freeze({ operationId, scalarOffset }));
    }
    return Promise.resolve(found);
  }

  carried(
    target: Ref<"text"> | null,
    indexes: readonly number[],
  ): Promise<ReadonlyMap<number, ReadonlySet<string>>> {
    const held = record(this.keys[target === null ? ROOT : text(target.id)]);
    const found = new Map<number, ReadonlySet<string>>();
    for (const index of indexes) {
      const keys = held?.[String(index)];
      found.set(
        index,
        new Set(Array.isArray(keys) ? keys.filter((key) => typeof key === "string") : []),
      );
    }
    return Promise.resolve(found);
  }

  #observed(target: Ref | null): Json | undefined {
    const id = target === null ? ROOT : text(target.id);
    const observed = this.table[id];
    return observed !== null && typeof observed === "object" ? (observed as Json) : undefined;
  }

  #list(observed: Json | undefined, key: string): Json[] {
    const entries = observed?.[key];
    return Array.isArray(entries)
      ? entries.filter((entry): entry is Json => entry !== null && typeof entry === "object")
      : [];
  }

  /** A container a value names, as the device's reads name it. */
  #ref(value: unknown): Ref | undefined {
    if (value === null || typeof value !== "object" || !("type" in value)) return undefined;
    if (value.type !== "container" || !("containerId" in value)) return undefined;
    const id = value.containerId;
    if (typeof id !== "string") return undefined;
    const kind = (this.table[id] as { kind?: unknown } | undefined)?.kind;
    if (typeof kind !== "string") return undefined;
    return Object.freeze({
      id: Token.identity("container", this.scope, raw(id)),
      kind: kind as ContainerKind,
    }) as Ref;
  }
}

/** The bytes `width` long a hex id on the wire spells, or `undefined` for text that spells none. */
function spelled(text: string, width: number): Uint8Array | undefined {
  return text.length === 2 * width && /^[0-9a-f]*$/.test(text) ? unhex(text) : undefined;
}

/** An operation's twenty-six bytes from its id. */
function raw(id: string): Uint8Array {
  return spelled(id, 26) ?? new Uint8Array(26);
}

/** The hex id a token's operation is keyed by on the wire. */
function text(token: { readonly bytes: ArrayBuffer; readonly key: string }): string {
  const named = Token.decode(token);
  return named === undefined ? "" : Hex.encode(named.raw);
}
