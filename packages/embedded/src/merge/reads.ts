import type { ContainerRef, ScalarSelector, SequenceEntry, TreeEntry } from "./binding";
import type { Editor } from "./editor";
import { itemId, operationText } from "./frame";
import type { Base, BaseElement, BaseNode } from "./nested";
import type { ContainerKind } from "./operation";
import { Token } from "./token";
import type * as wire from "./wire";

type Ref<K extends ContainerKind = ContainerKind> = ContainerRef<unknown, K>;

const PAGE = { numItems: 64 } as const;

/** The scalars a text renders at each of `indexes`, read from the field in one request. */
export type Locate = (
  target: Ref<"text"> | null,
  indexes: readonly number[],
) => Promise<ReadonlyMap<number, ScalarSelector<unknown>>>;

/** The base a device's document diff reads: its own field, through the editor's reads. */
export class Reads implements Base {
  constructor(
    private readonly editor: Editor,
    readonly locate: Locate,
  ) {}

  async containers(target: Ref<"map"> | null): Promise<ReadonlyMap<string, Ref>> {
    const found = new Map<string, Ref>();
    let cursor: string | null = null;
    for (;;) {
      const request: wire.Request<unknown, "map", "list"> = {
        address: { kind: "map", ref: target },
        method: "list",
        args: { paginationOpts: { ...PAGE, cursor } },
      };
      const page = await this.editor.read(request);
      for (const entry of page.page) {
        const ref = container(entry.value);
        if (ref !== undefined) found.set(entry.key, ref);
      }
      if (page.isDone) return found;
      cursor = page.continueCursor;
    }
  }

  async elements(target: Ref<"sequence">): Promise<ReadonlyMap<string, BaseElement>> {
    const found = new Map<string, BaseElement>();
    let cursor: string | null = null;
    for (;;) {
      const request: wire.Request<unknown, "sequence", "list"> = {
        address: { kind: "sequence", ref: target },
        method: "list",
        args: { paginationOpts: { ...PAGE, cursor } },
      };
      const page = await this.editor.read(request);
      for (const entry of page.page) found.set(Reads.id(entry), Reads.element(entry));
      if (page.isDone) return found;
      cursor = page.continueCursor;
    }
  }

  async nodes(target: Ref<"tree">): Promise<ReadonlyMap<string, BaseNode>> {
    const found = new Map<string, BaseNode>();
    const parents: { id: string | null; node: TreeEntry<unknown, unknown>["id"] | null }[] = [
      { id: null, node: null },
    ];
    // The walk appends each node's children to the queue it is iterating, a level at a time.
    for (const parent of parents) {
      let cursor: string | null = null;
      for (;;) {
        const request: wire.Request<unknown, "tree", "list"> = {
          address: { kind: "tree", ref: target },
          method: "list",
          args: { parentNodeId: parent.node, paginationOpts: { ...PAGE, cursor } },
        };
        const page = await this.editor.read(request);
        for (const entry of page.page) {
          const id = Reads.id(entry);
          const item = container(entry.value);
          found.set(id, {
            node: entry.id,
            parent: parent.id,
            position: entry.positionId,
            item: item?.kind === "map" ? (item as Ref<"map">) : undefined,
          });
          parents.push({ id, node: entry.id });
        }
        if (page.isDone) break;
        cursor = page.continueCursor;
      }
    }
    return found;
  }

  async carried(
    target: Ref<"text"> | null,
    indexes: readonly number[],
  ): Promise<ReadonlyMap<number, ReadonlySet<string>>> {
    const keys = await Promise.all(
      indexes.map((index) =>
        this.editor.read({
          address: { kind: "text", ref: target },
          method: "carried",
          args: { index: BigInt(index) },
        }),
      ),
    );
    return new Map(indexes.map((index, at) => [index, new Set(keys[at])]));
  }

  /** The `_id` a list item renders: its element's operation, spelled as the projection spells it. */
  static id(entry: { readonly id: { readonly bytes: ArrayBuffer; readonly key: string } }): string {
    const named = Token.decode(entry.id);
    return named === undefined ? "" : itemId(operationText(named.raw));
  }

  static element(entry: SequenceEntry<unknown, unknown>): BaseElement {
    const item = container(entry.value);
    return {
      element: entry.id,
      position: entry.positionId,
      item: item?.kind === "map" ? (item as Ref<"map">) : undefined,
    };
  }
}

/** A read value that names a container, as a map entry or list element holds one. */
function container(value: unknown): Ref | undefined {
  if (value === null || typeof value !== "object" || !("kind" in value) || !("id" in value))
    return undefined;
  const { kind, id } = value;
  if (typeof kind !== "string" || id === null || typeof id !== "object") return undefined;
  if (!("bytes" in id) || !("key" in id)) return undefined;
  return value as Ref;
}
