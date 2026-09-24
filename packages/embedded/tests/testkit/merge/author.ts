import { Frame, type GroupHeader } from "../../../src/merge/frame.js";
import { compareBytes, concat, unhex, hex } from "../../../src/merge/identity.js";
import {
  CONTAINER_KINDS,
  type AuthoredOperation,
  type ContainerKind,
  decodeAuthored,
  encodeAuthored,
} from "../../../src/merge/operation.js";
import { ByteReader } from "../../../src/merge/bytes.js";
import { refuse } from "../../../src/merge/refusal.js";
import type { MergeValue } from "../../../src/merge/value.js";

const encoder = new TextEncoder();

type FrozenContainer = {
  readonly id: Uint8Array;
  readonly kind: ContainerKind;
  readonly nodes: readonly Uint8Array[];
  readonly scalars: readonly Uint8Array[];
  readonly elements?: readonly Uint8Array[];
};

type OrderedKind = "sequence" | "text" | "tree";
type Affinity = "left" | "right";
type GroupPositionState = {
  readonly owner: GroupAuthor;
  readonly container: string | null;
  readonly kind: OrderedKind;
  readonly parent: string | null;
  readonly affinity: Affinity;
  readonly anchor: string;
};
declare const groupPositionBrand: unique symbol;
export type GroupPosition = { readonly [groupPositionBrand]: never };
const groupPositions = new WeakMap<GroupPosition, GroupPositionState>();

export class GroupAuthor {
  private readonly header: GroupHeader;
  private readonly operations: AuthoredOperation[] = [];
  private readonly containers = new Map<string, ContainerKind>();
  private readonly owners = new Map<string, string | null | undefined>();
  private readonly nodes = new Map<string, Set<string>>();
  private readonly scalars = new Map<string, Set<string>>();
  private readonly sequences = new Map<string, string[]>();
  private readonly trees = new Map<string, string[]>();

  constructor(
    header: GroupHeader,
    private readonly rootKind: ContainerKind,
    frozen: readonly FrozenContainer[] = [],
  ) {
    if (
      header.groupId.length !== 24 ||
      header.groupId.subarray(0, 16).every((byte) => byte === 0) ||
      header.authorContextRoot.length !== 32 ||
      header.epoch < 0n ||
      header.epoch > 0xffffffffffffffffn
    )
      refuse("invalidReference");
    this.header = structuredClone(header);
    this.nodes.set("", new Set());
    this.scalars.set("", new Set());
    if (rootKind === "sequence") this.sequences.set("", []);
    if (rootKind === "tree") this.trees.set(this.treeScope("", null), []);
    for (const container of frozen) {
      const id = this.identity(container.id, 25);
      if (this.containers.has(id) || !CONTAINER_KINDS.includes(container.kind))
        refuse("invalidReference");
      this.containers.set(id, container.kind);
      this.nodes.set(id, new Set(container.nodes.map((node) => this.identity(node, 25))));
      this.scalars.set(id, new Set(container.scalars.map((scalar) => this.identity(scalar, 27))));
      if (container.kind === "sequence")
        this.sequences.set(
          id,
          (container.elements ?? []).map((element) => this.identity(element, 25)),
        );
      if (container.kind === "tree") this.trees.set(this.treeScope(id, null), []);
    }
  }

  containerCreate(kind: ContainerKind): Uint8Array {
    const tag = CONTAINER_KINDS.indexOf(kind);
    if (tag < 0) refuse("invalidReference");
    const id = this.push({ type: "containerCreate", kind: tag });
    const key = hex(id);
    this.containers.set(key, kind);
    this.owners.set(key, undefined);
    this.nodes.set(key, new Set());
    this.scalars.set(key, new Set());
    if (kind === "sequence") this.sequences.set(key, []);
    if (kind === "tree") this.trees.set(this.treeScope(key, null), []);
    return id;
  }

  containerValue(id: Uint8Array): MergeValue {
    if (!this.containers.has(this.identity(id, 25))) refuse("invalidReference");
    return { kind: "container", operationId: id.slice() };
  }

  mapAssign(container: Uint8Array | null, key: string, value: MergeValue): Uint8Array {
    const owner = this.requireKind(container, "map");
    const children = this.publications(value);
    const id = this.push({ type: "mapAssign", address: container, key: this.utf8(key), value });
    for (const child of children) this.owners.set(child, owner);
    return id;
  }

  treeInsert(
    container: Uint8Array,
    parent: Uint8Array | null,
    after: Uint8Array | null,
    value: MergeValue,
  ): Uint8Array {
    const owner = this.requireKind(container, "tree")!;
    this.requireMember(this.nodes.get(owner), parent, 25);
    const scope = this.treeScope(owner, parent === null ? null : this.identity(parent, 25));
    const order = this.trees.get(scope);
    const insertionIndex = this.insertionIndex(order, after, 25);
    const children = this.publications(value);
    const id = this.push({ type: "treeInsert", address: container, parent, after, value });
    for (const child of children) this.owners.set(child, owner);
    this.nodes.get(owner)!.add(hex(id));
    order!.splice(insertionIndex, 0, hex(id));
    this.trees.set(this.treeScope(owner, hex(id)), []);
    return id;
  }

  sequenceInsertAt(
    container: Uint8Array | null,
    position: GroupPosition,
    value: MergeValue,
  ): Uint8Array {
    const owner = this.requireKind(container, "sequence");
    const order = this.sequences.get(owner ?? "");
    const after = this.resolvePosition(container, position, "sequence", order);
    const children = this.publications(value);
    const id = this.push({ type: "sequenceInsert", address: container, after, value });
    for (const child of children) this.owners.set(child, owner);
    order!.splice(this.insertionIndex(order, after, 25), 0, hex(id));
    return id;
  }

  textInsert(
    container: Uint8Array,
    after: Uint8Array | null,
    text: string,
  ): { operationId: Uint8Array; scalars: Uint8Array[] } {
    return this.textInsertRaw(container, after, text);
  }

  private textInsertRaw(
    container: Uint8Array | null,
    after: Uint8Array | null,
    text: string,
  ): { operationId: Uint8Array; scalars: Uint8Array[] } {
    const owner = this.requireKind(container, "text");
    this.requireMember(this.scalars.get(owner ?? ""), after, 27);
    const encoded = this.utf8(text);
    const count = Array.from(text).length;
    if (count === 0 || count > 32768) refuse("limitExceeded");
    const operationId = this.push({ type: "textInsert", address: container, after, text: encoded });
    const scalars = Array.from({ length: count }, (_, offset) =>
      concat(operationId, Uint8Array.of(offset >> 8, offset & 255)),
    );
    const order = [...this.scalars.get(owner ?? "")!];
    order.splice(after === null ? 0 : order.indexOf(hex(after)) + 1, 0, ...scalars.map(hex));
    this.scalars.set(owner ?? "", new Set(order));
    return { operationId, scalars };
  }

  textInsertAt(
    container: Uint8Array | null,
    position: GroupPosition,
    text: string,
  ): { operationId: Uint8Array; scalars: Uint8Array[] } {
    const owner = this.requireKind(container, "text");
    const order = [...(this.scalars.get(owner ?? "") ?? [])];
    const after = this.resolvePosition(container, position, "text", order);
    return this.textInsertRaw(container, after, text);
  }

  treeInsertAt(
    container: Uint8Array | null,
    position: GroupPosition,
    value: MergeValue,
  ): Uint8Array {
    const state = this.positionState(container, position, "tree");
    const owner = this.requireKind(container, "tree");
    const order = this.trees.get(this.treeScope(owner ?? "", state.parent));
    const after = this.resolveAnchor(state, order);
    const parent = state.parent === null ? null : unhex(state.parent);
    if (container === null) {
      this.requireMember(this.nodes.get(""), parent, 25);
      const insertionIndex = this.insertionIndex(order, after, 25);
      const children = this.publications(value);
      const id = this.push({ type: "treeInsert", address: null, parent, after, value });
      for (const child of children) this.owners.set(child, null);
      this.nodes.get("")!.add(hex(id));
      order!.splice(insertionIndex, 0, hex(id));
      this.trees.set(this.treeScope("", hex(id)), []);
      return id;
    }
    return this.treeInsert(container, parent, after, value);
  }

  positionCapture(
    container: Uint8Array | null,
    parent: Uint8Array | null,
    index: bigint,
    affinity: Affinity,
  ): GroupPosition {
    if (affinity !== "left" && affinity !== "right") refuse("invalidReference");
    if (index < 0n || index > BigInt(Number.MAX_SAFE_INTEGER)) refuse("invalidReference");
    const owner = container === null ? null : this.identity(container, 25);
    const kind = (owner === null ? this.rootKind : this.containers.get(owner)) as OrderedKind;
    if (kind !== "sequence" && kind !== "text" && kind !== "tree") refuse("invalidReference");
    if (kind !== "tree" && parent !== null) refuse("invalidReference");
    const parentKey = parent === null ? null : this.identity(parent, 25);
    if (parent !== null) this.requireMember(this.nodes.get(owner ?? ""), parent, 25);
    const order =
      kind === "sequence"
        ? this.sequences.get(owner ?? "")
        : kind === "text"
          ? [...(this.scalars.get(owner ?? "") ?? [])]
          : this.trees.get(this.treeScope(owner ?? "", parentKey));
    const at = Number(index);
    if (order === undefined || at > order.length) refuse("invalidReference");
    const anchor =
      affinity === "left"
        ? at === 0
          ? "start"
          : order[at - 1]!
        : at === order.length
          ? "end"
          : order[at]!;
    const position = Object.freeze({}) as GroupPosition;
    groupPositions.set(position, {
      owner: this,
      container: owner,
      kind,
      parent: parentKey,
      affinity,
      anchor,
    });
    return position;
  }

  textMarkAssign(
    container: Uint8Array,
    scalars: readonly Uint8Array[],
    key: string,
    value: MergeValue,
    affinity: number,
  ): Uint8Array {
    const owner = this.requireKind(container, "text")!;
    for (const scalar of scalars) this.requireMember(this.scalars.get(owner), scalar, 27);
    if (!Number.isInteger(affinity) || affinity < 0 || affinity > 3) refuse("invalidReference");
    const order = [...this.scalars.get(owner)!];
    const range = scalars.map(hex);
    const start = order.indexOf(range[0] ?? "");
    if (start < 0 || range.some((scalar, index) => order[start + index] !== scalar))
      refuse("invalidReference");
    if (this.publications(value).length > 0) refuse("invalidOwnership");
    return this.push({
      type: "textMarkAssign",
      address: container,
      scalarIds: scalars,
      key: this.utf8(key),
      value,
      affinity,
    });
  }

  finish(): { bytes: Uint8Array; groupId: Uint8Array; operationIds: Uint8Array[] } {
    for (const child of this.owners.keys()) {
      const seen = new Set<string>();
      let current: string | null = child;
      while (current !== null && this.owners.has(current)) {
        if (seen.has(current)) refuse("invalidOwnership");
        seen.add(current);
        const owner = this.owners.get(current);
        if (owner === undefined) refuse("invalidOwnership");
        current = owner;
      }
    }
    const bytes = new Frame(this.header, this.operations).bytes;
    if (bytes.length > 262144) refuse("limitExceeded");
    return {
      bytes,
      groupId: this.header.groupId.slice(),
      operationIds: this.operations.map((_, ordinal) =>
        concat(this.header.groupId, Uint8Array.of(ordinal)),
      ),
    };
  }

  private push(operation: AuthoredOperation): Uint8Array {
    if (this.operations.length >= 256) refuse("limitExceeded");
    const reader = new ByteReader(encodeAuthored(operation));
    const copied = decodeAuthored(reader);
    if (reader.rest.length > 0) refuse("trailingBytes");
    const id = concat(this.header.groupId, Uint8Array.of(this.operations.length));
    this.operations.push(copied);
    return id;
  }

  private requireKind(container: Uint8Array | null, kind: ContainerKind): string | null {
    const id = container === null ? null : this.identity(container, 25);
    if ((id === null ? this.rootKind : this.containers.get(id)) !== kind)
      refuse("invalidReference");
    return id;
  }

  private positionState(
    container: Uint8Array | null,
    position: GroupPosition,
    kind: OrderedKind,
  ): GroupPositionState {
    const state = groupPositions.get(position);
    const owner = container === null ? null : this.identity(container, 25);
    if (
      state === undefined ||
      state.owner !== this ||
      state.container !== owner ||
      state.kind !== kind
    )
      refuse("invalidReference");
    return state;
  }

  private resolvePosition(
    container: Uint8Array | null,
    position: GroupPosition,
    kind: "sequence" | "text",
    order: readonly string[] | undefined,
  ): Uint8Array | null {
    return this.resolveAnchor(this.positionState(container, position, kind), order);
  }

  private resolveAnchor(
    state: GroupPositionState,
    order: readonly string[] | undefined,
  ): Uint8Array | null {
    if (order === undefined) refuse("invalidReference");
    if (state.affinity === "left") {
      if (state.anchor === "start") return null;
      if (state.anchor === "end" || !order.includes(state.anchor)) refuse("invalidReference");
      return unhex(state.anchor);
    }
    if (state.anchor === "end") {
      const last = order.at(-1);
      return last === undefined ? null : unhex(last);
    }
    const right = order.indexOf(state.anchor);
    if (right < 0) refuse("invalidReference");
    return right === 0 ? null : unhex(order[right - 1]!);
  }

  private insertionIndex(
    order: readonly string[] | undefined,
    after: Uint8Array | null,
    width: number,
  ): number {
    if (order === undefined) refuse("invalidReference");
    if (after === null) return 0;
    const index = order.indexOf(this.identity(after, width));
    if (index < 0) refuse("invalidReference");
    return index + 1;
  }

  private treeScope(container: string, parent: string | null): string {
    return `${container}/${parent ?? "root"}`;
  }

  private requireMember(
    members: Set<string> | undefined,
    value: Uint8Array | null,
    width: number,
  ): void {
    if (value !== null && !members?.has(this.identity(value, width))) refuse("invalidReference");
  }

  private identity(value: Uint8Array, width: number): string {
    if (value.length !== width || value.subarray(0, 16).every((byte) => byte === 0))
      refuse("invalidReference");
    if (
      width === 27 &&
      new DataView(value.buffer, value.byteOffset, value.byteLength).getUint16(25) > 32767
    )
      refuse("invalidReference");
    return hex(value);
  }

  private utf8(value: string): Uint8Array {
    const bytes = encoder.encode(value);
    if (new TextDecoder().decode(bytes) !== value) refuse("invalidUtf8");
    return bytes;
  }

  private publications(value: MergeValue): string[] {
    this.validateValue(value);
    const pending = [value];
    const children = new Set<string>();
    while (pending.length > 0) {
      const current = pending.pop()!;
      if (current.kind === "container") {
        const id = this.identity(current.operationId, 25);
        if (!this.containers.has(id)) refuse("invalidReference");
        if (!this.owners.has(id) || this.owners.get(id) !== undefined || children.has(id))
          refuse("invalidOwnership");
        children.add(id);
      } else if (current.kind === "array") pending.push(...current.items);
      else if (current.kind === "object")
        pending.push(...current.entries.map((entry) => entry.value));
    }
    return [...children];
  }

  private validateValue(value: MergeValue): void {
    const pending: MergeValue[] = [value];
    while (pending.length > 0) {
      const current = pending.pop()!;
      switch (current.kind) {
        case "null":
          break;
        case "boolean":
          if (typeof current.value !== "boolean") refuse("invalidReference");
          break;
        case "string":
          this.utf8(current.value);
          break;
        case "bigint":
          if (typeof current.value !== "bigint") refuse("invalidReference");
          break;
        case "number": {
          const bits = current.bits;
          if (typeof bits !== "bigint" || bits < 0n || bits > 0xffffffffffffffffn)
            refuse("invalidReference");
          const nan =
            (bits & 0x7ff0000000000000n) === 0x7ff0000000000000n &&
            (bits & 0x000fffffffffffffn) !== 0n;
          if (nan && bits !== 0x7ff8000000000000n) refuse("invalidReference");
          break;
        }
        case "bytes":
          if (!(current.value instanceof Uint8Array)) refuse("invalidReference");
          break;
        case "container":
          break;
        case "array":
          if (!Array.isArray(current.items)) refuse("invalidReference");
          pending.push(...current.items);
          break;
        case "object": {
          if (!Array.isArray(current.entries)) refuse("invalidReference");
          let previous: Uint8Array | null = null;
          for (const entry of current.entries) {
            const key = this.utf8(entry.key);
            if (previous !== null && compareBytes(previous, key) >= 0) refuse("invalidReference");
            previous = key;
            pending.push(entry.value);
          }
          break;
        }
        default:
          refuse("invalidReference");
      }
    }
  }
}
