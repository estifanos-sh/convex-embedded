import {
  defaultBlockSpecs,
  defaultStyleSpecs,
  docToBlocks,
  type Block,
  type BlockCache,
} from "@blocknote/core";
import type { Transaction } from "prosemirror-state";
import type {
  DocContainerHandle,
  DocHandle,
  DocStatus,
  PlanGroup,
  PlanScalar,
  PlanScalarRun,
  PlanTarget,
  PlanToken,
} from "@estifanos-sh/convex-embedded/browser";

export type EditorProjection = Record<string, import("convex/values").Value>;
export type EditorField = DocHandle<EditorProjection>;
export type EditorStatus = DocStatus & { queued: boolean };

export function equalEditorStatus(a: EditorStatus, b: EditorStatus): boolean {
  return (
    a.lifecycle === b.lifecycle &&
    a.draft === b.draft &&
    a.queued === b.queued &&
    a.error?.code === b.error?.code &&
    a.error?.message === b.error?.message
  );
}

type Token = PlanToken;
type Ref<K extends "map" | "text" | "tree"> = { id: Token; kind: K };
type Scalar = { operationId: Token; scalarOffset: number };
export type Inline = Exclude<Block["content"], undefined | { type: "tableContent" }>;
type TableContent = Extract<NonNullable<Block["content"]>, { type: "tableContent" }>;
type Cell = TableContent["rows"][number]["cells"][number];
type Target<K extends "map" | "text" | "tree"> = PlanTarget<K>;
type NodeTarget = Token | ReturnType<PlanGroup["tree"]["insert"]>["id"];
type Placement = Token | ReturnType<PlanGroup["tree"]["insert"]>["positionId"];
type MapPlanGroup<RootSetMember> = PlanGroup<"map", RootSetMember>;

type TextBinding = { ref: Token; scalars: Scalar[] };
/**
 * What one group wrote into one text, as the plan reports it: the scalars it retracted at
 * `prefix` and the write whose `count` scalars replaced them. `write` is a plan symbol while the
 * plan is built and the write's operation token once the group is authored.
 */
export type TextWrite<Write = Token> = {
  readonly key: string;
  readonly prefix: number;
  readonly removed: number;
  readonly count: number;
  readonly write: Write | null;
};
type PlannedTextWrite = TextWrite<ReturnType<MapPlanGroup<unknown>["text"]["insert"]>["id"]>;
/** The result an editor group resolves to: the text it wrote, by binding key. */
export type EditorGroupResult<Write = Token> = { readonly texts: readonly TextWrite<Write>[] };
type BlockBinding = {
  id: Token;
  positionId: Token;
  map: Token;
  parent: string | null;
  props: string[];
  type: Block["type"];
};
type CellBinding = { id: Token; positionId: Token; map: Token; text: TextBinding };
type RowBinding = { id: Token; positionId: Token; map: Token; tree: Token; cells: CellBinding[] };
type TableBinding = { ref: Token; rows: RowBinding[] };
export type EditorTransaction = Pick<Transaction, "before" | "doc" | "docChanged">;

export type EditorState = {
  /** The blocks tree, or `null` while the field has none: no device has written a block yet. */
  tree: Token | null;
  blocks: Map<string, BlockBinding>;
  texts: Map<string, TextBinding>;
  tables: Map<string, TableBinding>;
};

const affinity = { start: "fixed", end: "fixed" } as const;
const marks = new Set([...Object.keys(defaultStyleSpecs), "link"]);

function checkedMark(key: string, value: unknown): string | boolean {
  if (!marks.has(key) || (key === "link" && typeof value !== "string"))
    throw new Error("Invalid ProseMirror mark value");
  if (typeof value !== "string" && typeof value !== "boolean")
    throw new Error("Invalid ProseMirror mark value");
  return value;
}

function isBlockType(type: string): type is Block["type"] {
  return type in defaultBlockSpecs;
}

function required<T>(entries: Map<string, T>, key: string): T {
  const value = entries.get(key);
  if (!value) throw new Error(`Unknown editor target ${key}`);
  return value;
}

type Kind = "map" | "text" | "tree";
type Handle<K extends Kind> = DocContainerHandle<EditorProjection, K>;

function dynamic<K extends Kind>(value: unknown, kind: K): Ref<K> {
  if (
    !value ||
    typeof value !== "object" ||
    !("id" in value) ||
    !("kind" in value) ||
    (value as { kind: unknown }).kind !== kind
  )
    throw new Error(`Missing editor ${kind} container`);
  return value as Ref<K>;
}

async function handle<K extends Kind>(
  field: EditorField,
  value: unknown,
  kind: K,
): Promise<Handle<K>> {
  const found = await field.container.get({ ref: dynamic(value, kind) });
  if (found?.state !== "active") throw new Error(`Editor ${kind} container is not active`);
  return found.handle;
}

async function pages<T>(
  read: (paginationOpts: { numItems: number; cursor: string | null }) => Promise<{
    page: readonly T[];
    isDone: boolean;
    continueCursor: string;
  }>,
): Promise<T[]> {
  // A continuation cursor reads the field as it stood when its page was cut. A field that moved
  // under a read — a settlement landing between two pages — refuses the cursor, and the read
  // starts over on the field as it now stands.
  for (let attempt = 0; ; attempt++) {
    const result: T[] = [];
    let cursor: string | null = null;
    try {
      for (;;) {
        const page = await read({ numItems: 64, cursor });
        result.push(...page.page);
        if (page.isDone) return result;
        if (cursor === page.continueCursor) throw new Error("Editor read did not advance");
        cursor = page.continueCursor;
      }
    } catch (error) {
      if (cursor === null || attempt >= 4 || !isCutMismatch(error)) throw error;
    }
  }
}

function isCutMismatch(error: unknown): boolean {
  return error instanceof Error && error.message.includes("materialized cut mismatch");
}

function scalar(write: { id: PlanScalar["operationId"] }, offset: number): PlanScalar {
  return { operationId: write.id, scalarOffset: offset };
}

/** Selected scalars, in document order, as the runs their writes placed them in. */
function runs(scalars: readonly PlanScalar[]): PlanScalarRun[] {
  const result: PlanScalarRun[] = [];
  for (const item of scalars) {
    const last = result[result.length - 1];
    if (
      last &&
      last.operationId === item.operationId &&
      last.scalarOffset + last.count === item.scalarOffset
    ) {
      result[result.length - 1] = { ...last, count: last.count + 1 };
    } else result.push({ ...item, count: 1 });
  }
  return result;
}

/** Consecutive `scalars` whose `style` agrees, each stretch reported once with its style. */
function styleStretches<T>(
  scalars: readonly PlanScalar[],
  style: (index: number) => T | undefined,
): { scalars: PlanScalarRun[]; value: T }[] {
  const result: { scalars: PlanScalarRun[]; value: T }[] = [];
  for (let cursor = 0; cursor < scalars.length;) {
    const value = style(cursor);
    if (value === undefined) {
      cursor++;
      continue;
    }
    const start = cursor++;
    while (cursor < scalars.length && style(cursor) === value) cursor++;
    result.push({ scalars: runs(scalars.slice(start, cursor)), value });
  }
  return result;
}

/** One binding per scalar of a run, each addressing its scalar by the run's write and an offset. */
function expandScalars(run: { operationId: Token; scalarOffset: number; count: number }): Scalar[] {
  return Array.from({ length: run.count }, (_, index) => ({
    operationId: run.operationId,
    scalarOffset: run.scalarOffset + index,
  }));
}

function writeInline<RootSetMember>(
  group: MapPlanGroup<RootSetMember>,
  target: Target<"text">,
  content: Inline,
) {
  for (const inline of content) {
    const runs = inline.type === "link" ? inline.content : [inline];
    for (const run of runs) {
      if (!run.text) continue;
      const write = group.text.insert({ target, at: { type: "end" }, text: run.text });
      const scalars = [{ ...scalar(write, 0), count: write.scalarCount }];
      const styles = { ...run.styles, ...(inline.type === "link" ? { link: inline.href } : {}) };
      for (const [key, value] of Object.entries(styles)) {
        const mark = checkedMark(key, value);
        if (value !== false)
          group.text.mark.assign({ target, scalars, key, value: mark, affinity });
      }
    }
  }
}

function writeCell<RootSetMember>(
  group: MapPlanGroup<RootSetMember>,
  cells: Target<"tree">,
  at: { type: "start" | "end" } | { type: "before" | "after"; anchor: Placement },
  cell: Cell,
) {
  const map = group.map();
  const node = group.tree.insert({ target: cells, parent: null, at, value: map });
  group.map.assign({ target: map, key: "styledCell", value: !Array.isArray(cell) });
  if (!Array.isArray(cell))
    for (const [key, value] of Object.entries(cell.props))
      if (value !== undefined) group.map.assign({ target: map, key: `prop:${key}`, value });
  const text = group.text();
  group.map.assign({ target: map, key: "content", value: text });
  writeInline(group, text, Array.isArray(cell) ? cell : cell.content);
  return node;
}

function writeTable<RootSetMember>(
  group: MapPlanGroup<RootSetMember>,
  map: Target<"map">,
  content: TableContent,
) {
  group.map.assign({
    target: map,
    key: "columnWidths",
    value: content.columnWidths.map((width) => width ?? null),
  });
  if (content.headerRows !== undefined)
    group.map.assign({ target: map, key: "headerRows", value: content.headerRows });
  if (content.headerCols !== undefined)
    group.map.assign({ target: map, key: "headerCols", value: content.headerCols });
  const rows = group.tree();
  group.map.assign({ target: map, key: "content", value: rows });
  for (const row of content.rows) {
    const rowMap = group.map();
    group.tree.insert({ target: rows, parent: null, at: { type: "end" }, value: rowMap });
    const cells = group.tree();
    group.map.assign({ target: rowMap, key: "cells", value: cells });
    for (const cell of row.cells) writeCell(group, cells, { type: "end" }, cell);
  }
}

function writeBlock<RootSetMember>(
  group: MapPlanGroup<RootSetMember>,
  tree: Target<"tree">,
  parent: NodeTarget | null,
  at: { type: "start" | "end" } | { type: "after"; anchor: Placement },
  block: Block,
  planned?: Map<string, { id: NodeTarget; positionId: Placement }>,
) {
  if (!block.id || !(block.type in defaultBlockSpecs))
    throw new Error("Unsupported BlockNote block");
  const map = group.map();
  const node = group.tree.insert({ target: tree, parent, at, value: map });
  planned?.set(block.id, node);
  group.map.assign({ target: map, key: "id", value: block.id });
  group.map.assign({ target: map, key: "type", value: block.type });
  for (const [key, value] of Object.entries(block.props ?? {}))
    if (value !== undefined) group.map.assign({ target: map, key: `prop:${key}`, value });
  if (Array.isArray(block.content)) {
    const text = group.text();
    group.map.assign({ target: map, key: "content", value: text });
    writeInline(group, text, block.content);
  } else if (block.content?.type === "tableContent") writeTable(group, map, block.content);
  for (const child of block.children ?? [])
    writeBlock(group, tree, node.id, { type: "end" }, child, planned);
  return node;
}

export function initializeEditor<RootSetMember>(
  group: MapPlanGroup<RootSetMember>,
  blocks: readonly Block[],
) {
  const tree = group.tree();
  group.map.assign({ target: group.root, key: "blocks", value: tree });
  for (const block of blocks) writeBlock(group, tree, null, { type: "end" }, block);
}

function properties(data: Record<string, unknown>) {
  return Object.fromEntries(
    Object.entries(data)
      .filter(([key]) => key.startsWith("prop:"))
      .map(([key, value]) => [key.slice(5), value]),
  );
}

async function readInline(field: EditorField, value: unknown, key: string, state: EditorState) {
  const ref = dynamic(value, "text");
  const text = await handle(field, ref, "text");
  const runs = await pages((paginationOpts) => text.list({ paginationOpts }));
  const scalars = runs.flatMap((run) => run.scalars.flatMap(expandScalars));
  state.texts.set(key, { ref: ref.id, scalars });
  const content: Inline = [];
  for (const run of runs) {
    const entries = run.marks;
    const styles = Object.fromEntries(
      entries.filter((entry) => entry.key !== "link").map((entry) => [entry.key, entry.value]),
    );
    const link = entries.find((entry) => entry.key === "link");
    const item = { type: "text" as const, text: run.text, styles };
    const previous = content.at(-1);
    const same = (other: Record<string, unknown>) =>
      Object.keys(other).length === Object.keys(styles).length &&
      Object.entries(styles).every(([name, style]) => other[name] === style);
    if (link) {
      if (typeof link.value !== "string") throw new Error("Invalid native link mark");
      if (
        previous?.type === "link" &&
        previous.href === link.value &&
        same(previous.content.at(-1)!.styles)
      )
        previous.content.at(-1)!.text += run.text;
      else content.push({ type: "link", href: link.value, content: [item] });
    } else if (previous?.type === "text" && same(previous.styles)) previous.text += run.text;
    else content.push(item);
  }
  return content;
}

function requiredTree(state: EditorState): Token {
  if (state.tree === null) throw new Error("The editor has no blocks tree yet");
  return state.tree;
}

export async function readEditor(
  field: EditorField,
): Promise<{ document: Block[]; state: EditorState }> {
  const root = await field.root.get({ key: "blocks" });
  if (root === null) {
    return {
      document: [],
      state: { tree: null, blocks: new Map(), texts: new Map(), tables: new Map() },
    };
  }
  const treeRef = dynamic(root.value, "tree");
  const state: EditorState = {
    tree: treeRef.id,
    blocks: new Map(),
    texts: new Map(),
    tables: new Map(),
  };
  return { document: await editorReader(field, state).readBlocks(null, null), state };
}

/** A tree node as the blocks tree lists it, or as a change to it names it. */
type BlockNode = { id: Token; positionId: Token; value: unknown };

/**
 * Reads of the document's blocks against one state: the whole document, one node's block with
 * its children, or the order of a parent's children. Every read registers what it binds in
 * `state`.
 */
function editorReader(field: EditorField, state: EditorState) {
  const tree = () => handle(field, { id: requiredTree(state), kind: "tree" }, "tree");
  const readMap = async (map: Handle<"map">) =>
    Object.fromEntries(
      (await pages((paginationOpts) => map.list({ paginationOpts }))).map((entry) => [
        entry.key,
        entry.value,
      ]),
    );
  const readContent = async (
    data: Record<string, unknown>,
    id: string,
  ): Promise<Block["content"]> => {
    let content: Block["content"];
    if (data.content) {
      if ((data.content as { kind?: string }).kind === "text")
        content = await readInline(field, data.content, id, state);
      else {
        const rowsRef = dynamic(data.content, "tree");
        const rows = await handle(field, rowsRef, "tree");
        const table: TableBinding = { ref: rowsRef.id, rows: [] };
        state.tables.set(id, table);
        const renderedRows = [];
        for (const [rowIndex, row] of (
          await pages((paginationOpts) => rows.list({ parentNodeId: null, paginationOpts }))
        ).entries()) {
          const rowRef = dynamic(row.value, "map");
          const rowMap = await handle(field, rowRef, "map");
          const rowData = await readMap(rowMap);
          const cellsRef = dynamic(rowData.cells, "tree");
          const cells = await handle(field, cellsRef, "tree");
          const binding: RowBinding = {
            id: row.id,
            positionId: row.positionId,
            map: rowRef.id,
            tree: cellsRef.id,
            cells: [],
          };
          table.rows.push(binding);
          const renderedCells = [];
          for (const [cellIndex, cell] of (
            await pages((paginationOpts) => cells.list({ parentNodeId: null, paginationOpts }))
          ).entries()) {
            const cellRef = dynamic(cell.value, "map");
            const cellMap = await handle(field, cellRef, "map");
            const cellData = await readMap(cellMap);
            const textKey = `${id}/row/${rowIndex}/cell/${cellIndex}`;
            const inline = await readInline(field, cellData.content, textKey, state);
            binding.cells.push({
              id: cell.id,
              positionId: cell.positionId,
              map: cellRef.id,
              text: required(state.texts, textKey),
            });
            renderedCells.push(
              cellData.styledCell
                ? { type: "tableCell", props: properties(cellData), content: inline }
                : inline,
            );
          }
          renderedRows.push({ cells: renderedCells });
        }
        content = {
          type: "tableContent",
          columnWidths: (data.columnWidths as (number | null)[]).map((width) => width ?? undefined),
          ...(data.headerRows === undefined ? {} : { headerRows: data.headerRows }),
          ...(data.headerCols === undefined ? {} : { headerCols: data.headerCols }),
          rows: renderedRows,
        } as Block["content"];
      }
    }
    return content;
  };
  const siblings = async (parentNodeId: Token | null): Promise<BlockNode[]> =>
    await pages(async (paginationOpts) => (await tree()).list({ parentNodeId, paginationOpts }));
  const readNodes = async (nodes: BlockNode[], parent: string | null): Promise<Block[]> => {
    // Sibling blocks are read together: every read is a round trip to the storage worker, and a
    // document's blocks are independent until their order is assembled below.
    const read = await Promise.all(
      nodes.map(async (node) => {
        const mapRef = dynamic(node.value, "map");
        const map = await handle(field, mapRef, "map");
        return { node, mapRef, data: await readMap(map) };
      }),
    );
    const registered: Array<{
      node: BlockNode;
      data: Record<string, unknown>;
      id: string;
      type: Block["type"];
    }> = [];
    for (const { node, mapRef, data } of read) {
      const type = data.type;
      if (typeof data.id !== "string" || typeof type !== "string" || !isBlockType(type))
        throw new Error("Invalid editor block metadata");
      const id = data.id;
      if (state.blocks.has(id)) continue;
      state.blocks.set(id, {
        id: node.id,
        positionId: node.positionId,
        map: mapRef.id,
        parent,
        props: Object.keys(properties(data)),
        type,
      });
      registered.push({ node, data, id, type });
    }
    const bodies = await Promise.all(
      registered.map(async ({ node, data, id, type }) => {
        const [content, children] = await Promise.all([
          readContent(data, id),
          readBlocks(node.id, id),
        ]);
        return { data, id, type, content, children };
      }),
    );
    return bodies.map(
      ({ data, id, type, content, children }) =>
        ({
          id,
          type,
          props: properties(data),
          ...(content === undefined ? {} : { content }),
          children,
        }) as Block,
    );
  };
  const readBlocks = async (parentNodeId: Token | null, parent: string | null): Promise<Block[]> =>
    readNodes(await siblings(parentNodeId), parent);
  return { readBlocks, readNodes, siblings };
}

/** The block a tree node holds, with its children, bound into `state`. */
export async function readEditorBlock(
  field: EditorField,
  state: EditorState,
  node: BlockNode,
  parent: string | null,
): Promise<Block | undefined> {
  const [block] = await editorReader(field, state).readNodes([node], parent);
  return block;
}

/** The ids of a parent's children, in order, as the blocks tree currently places them. */
export async function readEditorSiblings(
  field: EditorField,
  state: EditorState,
  parentNodeId: Token | null,
): Promise<Token[]> {
  return (await editorReader(field, state).siblings(parentNodeId)).map((node) => node.id);
}

/** Forget a block and everything under it; what the tree no longer holds. */
export function forgetEditorBlock(state: EditorState, id: string): string[] {
  const removed: string[] = [];
  const pending = [id];
  while (pending.length) {
    const current = pending.pop()!;
    if (!state.blocks.delete(current)) continue;
    removed.push(current);
    state.texts.delete(current);
    state.tables.delete(current);
    for (const [key, binding] of state.blocks) if (binding.parent === current) pending.push(key);
    for (const key of state.texts.keys())
      if (key.startsWith(`${current}/`)) state.texts.delete(key);
  }
  return removed;
}

type EditorBlockEntry = { block: Block; parent: string | null; index: number };
type EditorDocumentBlocks = Map<string, EditorBlockEntry>;

function flatten(
  blocks: readonly Block[],
  parent: string | null = null,
  output: EditorDocumentBlocks = new Map(),
) {
  blocks.forEach((block, index) => {
    if (!block.id || output.has(block.id))
      throw new Error("Transactions require normalized unique BlockNote IDs");
    output.set(block.id, { block, parent, index });
    flatten(block.children, block.id, output);
  });
  return output;
}

/**
 * Blocks converted from ProseMirror nodes, by node. A transaction leaves every untouched node in
 * place, so converting the documents around it costs the changed blocks alone and an unchanged
 * block is the same object before and after — which is how the text path recognizes it.
 */
const blockCache: BlockCache = new WeakMap();

export function editorTransactionBlocks(
  transaction: EditorTransaction,
): [before: EditorDocumentBlocks, after: EditorDocumentBlocks] {
  const schema = transaction.doc.type.schema;
  return [
    flatten(
      docToBlocks(
        transaction.before,
        schema,
        undefined,
        undefined,
        undefined,
        blockCache,
      ) as Block[],
    ),
    flatten(
      docToBlocks(transaction.doc, schema, undefined, undefined, undefined, blockCache) as Block[],
    ),
  ];
}

/**
 * Whether a change would author anything. The editor re-creates block objects on its own — a
 * document replaced under it, a normalization pass — and a group that says nothing is not a
 * group the field accepts, so a change with no block added, removed, moved, or altered is
 * skipped before it is authored.
 */
export function editorTransactionAuthors(
  before: EditorDocumentBlocks,
  after: EditorDocumentBlocks,
): boolean {
  if (before.size !== after.size) return true;
  for (const [id, entry] of after) {
    const prior = before.get(id);
    if (!prior || prior.parent !== entry.parent || prior.index !== entry.index) return true;
    if (prior.block === entry.block) continue;
    if (
      prior.block.type !== entry.block.type ||
      JSON.stringify(prior.block.props) !== JSON.stringify(entry.block.props) ||
      JSON.stringify(prior.block.content) !== JSON.stringify(entry.block.content)
    )
      return true;
  }
  return false;
}

/**
 * The most blocks one group changes. A group carries at most 256 operations and a written block
 * is around ten of them — its map, its placement, its type and props, its text — so a change
 * touching more blocks than this is authored as a chain of groups, each standing on the last.
 */
export const EDITOR_GROUP_BLOCKS = 16;

/**
 * A change split into steps of at most `limit` changed blocks, each step a document on the way
 * from `before` to `after`. Blocks are taken in document order, so a step never holds a block
 * whose parent is still to come, and every block the change removes goes in the first step.
 */
export function editorTransactionSteps(
  before: EditorDocumentBlocks,
  after: EditorDocumentBlocks,
  limit = EDITOR_GROUP_BLOCKS,
): Array<[before: EditorDocumentBlocks, after: EditorDocumentBlocks]> {
  const changed: string[] = [];
  for (const [id, entry] of after) {
    const prior = before.get(id);
    if (
      !prior ||
      prior.block !== entry.block ||
      prior.parent !== entry.parent ||
      prior.index !== entry.index
    )
      changed.push(id);
  }
  let removed = 0;
  for (const id of before.keys()) if (!after.has(id)) removed += 1;
  if (changed.length + removed <= limit) return [[before, after]];
  const steps: Array<[EditorDocumentBlocks, EditorDocumentBlocks]> = [];
  let from = before;
  const pending = new Set(changed);
  for (let at = 0; at < changed.length; at += limit) {
    for (const id of changed.slice(at, at + limit)) pending.delete(id);
    let to: EditorDocumentBlocks = after;
    if (pending.size > 0) {
      to = new Map();
      for (const [id, entry] of after) {
        if (pending.has(id) || (entry.parent !== null && !to.has(entry.parent))) continue;
        to.set(id, entry);
      }
    }
    steps.push([from, to]);
    from = to;
  }
  return steps;
}

export function editorBlocksToDocument(blocks: EditorDocumentBlocks): Block[] {
  return [...blocks.values()]
    .filter(({ parent }) => parent === null)
    .sort((a, b) => a.index - b.index)
    .map(({ block }) => block);
}

function inlineText(content: Inline | undefined) {
  let result = "";
  for (const inline of content ?? []) {
    const runs = inline.type === "link" ? inline.content : [inline];
    for (const run of runs) result += run.text;
  }
  return result;
}

function inlineScalars(content: Inline | undefined) {
  const result: { value: string; styles: Record<string, string | boolean> }[] = [];
  for (const inline of content ?? []) {
    const runs = inline.type === "link" ? inline.content : [inline];
    for (const run of runs)
      for (const value of Array.from(run.text))
        result.push({
          value,
          styles: { ...run.styles, ...(inline.type === "link" ? { link: inline.href } : {}) },
        });
  }
  return result;
}

export function editorTransactionTextTargets(
  state: EditorState,
  before: EditorDocumentBlocks,
  after: EditorDocumentBlocks,
): string[] | null {
  if (before.size !== after.size) return null;
  const targets: string[] = [];
  for (const [id, next] of after) {
    const prior = before.get(id);
    if (
      !prior ||
      !state.blocks.has(id) ||
      prior.parent !== next.parent ||
      prior.index !== next.index
    )
      return null;
    if (prior.block === next.block) continue;
    const oldContent = prior.block.content;
    const newContent = next.block.content;
    if (Array.isArray(oldContent) && Array.isArray(newContent)) {
      if (inlineText(oldContent) !== inlineText(newContent)) targets.push(id);
    } else if (JSON.stringify(oldContent) !== JSON.stringify(newContent)) return null;
  }
  return targets;
}

/**
 * Re-read the inline content of the top-level blocks whose text container is in `containers`,
 * and rebind their scalars. A text container that belongs to a table cell is not a block of its
 * own, and one this state has never read belongs to a block it has not seen; a change to either
 * is reported as structural instead, and the caller re-reads the document.
 */
export async function readEditorTexts(
  field: EditorField,
  state: EditorState,
  containers: ReadonlySet<string>,
): Promise<{ contents: Map<string, Inline>; structural: boolean }> {
  const keys: string[] = [];
  let matched = 0;
  let structural = false;
  for (const [key, binding] of state.texts) {
    if (!containers.has(binding.ref.key)) continue;
    matched++;
    if (state.blocks.has(key)) keys.push(key);
    else structural = true;
  }
  if (matched < containers.size) structural = true;
  const contents = new Map<string, Inline>();
  await Promise.all(
    keys.map(async (key) => {
      const ref = required(state.texts, key).ref;
      contents.set(key, await readInline(field, { id: ref, kind: "text" }, key, state));
    }),
  );
  return { contents, structural };
}

function updateText<RootSetMember>(
  group: MapPlanGroup<RootSetMember>,
  key: string,
  target: TextBinding,
  before: Inline | undefined,
  after: Inline | undefined,
  writes: PlannedTextWrite[],
) {
  const old = inlineScalars(before);
  const next = inlineScalars(after);
  let prefix = 0;
  while (prefix < old.length && prefix < next.length && old[prefix]!.value === next[prefix]!.value)
    prefix++;
  let suffix = 0;
  while (
    suffix + prefix < old.length &&
    suffix + prefix < next.length &&
    old[old.length - suffix - 1]!.value === next[next.length - suffix - 1]!.value
  )
    suffix++;
  const removed = target.scalars.slice(prefix, old.length - suffix);
  if (removed.length) group.text.retract({ target: target.ref, scalars: runs(removed) });
  const inserted = next.slice(prefix, next.length - suffix);
  if (removed.length && !inserted.length) {
    writes.push({ key, prefix, removed: removed.length, count: 0, write: null });
  }
  if (inserted.length) {
    const at =
      prefix < target.scalars.length
        ? { type: "before" as const, anchor: target.scalars[prefix]! }
        : prefix > 0
          ? { type: "after" as const, anchor: target.scalars[prefix - 1]! }
          : { type: "start" as const };
    const write = group.text.insert({
      target: target.ref,
      at,
      text: inserted.map((entry) => entry.value).join(""),
    });
    writes.push({ key, prefix, removed: removed.length, count: inserted.length, write: write.id });
    const written = inserted.map((_, offset) => scalar(write, offset));
    for (const key of marks) {
      for (const stretch of styleStretches(written, (index) => {
        const value = inserted[index]!.styles[key];
        return value === false ? undefined : value;
      })) {
        group.text.mark.assign({
          target: target.ref,
          scalars: stretch.scalars,
          key,
          value: checkedMark(key, stretch.value),
          affinity,
        });
      }
    }
  }
  // The retained scalars in document order, each paired with the style it had and the style it
  // has now, so a restyled selection is one mark operation per stretch rather than one per scalar.
  const retained = Array.from({ length: prefix + suffix }, (_, index) => {
    const oldIndex = index < prefix ? index : old.length - suffix + index - prefix;
    const nextIndex = index < prefix ? index : next.length - suffix + index - prefix;
    return { item: target.scalars[oldIndex]!, was: old[oldIndex]!, now: next[nextIndex]! };
  });
  const items = retained.map((entry) => entry.item);
  for (const key of marks) {
    const changed = (index: number) =>
      retained[index]!.was.styles[key] !== retained[index]!.now.styles[key];
    for (const stretch of styleStretches(items, (index) =>
      changed(index) ? (retained[index]!.now.styles[key] ?? null) : undefined,
    )) {
      if (stretch.value === null)
        group.text.mark.retract({ target: target.ref, scalars: stretch.scalars, key, affinity });
      else
        group.text.mark.assign({
          target: target.ref,
          scalars: stretch.scalars,
          key,
          value: checkedMark(key, stretch.value),
          affinity,
        });
    }
  }
}

function replaceContent<RootSetMember>(
  group: MapPlanGroup<RootSetMember>,
  map: Token,
  block: Block,
) {
  if (Array.isArray(block.content)) {
    const text = group.text();
    group.map.assign({ target: map, key: "content", value: text });
    writeInline(group, text, block.content);
  } else if (block.content?.type === "tableContent") writeTable(group, map, block.content);
  else group.map.retract({ target: map, key: "content" });
}

function inlineCell(cell: Cell) {
  return Array.isArray(cell) ? cell : cell.content;
}

function appendRow<RootSetMember>(
  group: MapPlanGroup<RootSetMember>,
  target: Token,
  at: { type: "start" | "end" } | { type: "before" | "after"; anchor: Placement },
  row: TableContent["rows"][number],
) {
  const map = group.map();
  const node = group.tree.insert({ target, parent: null, at, value: map });
  const cells = group.tree();
  group.map.assign({ target: map, key: "cells", value: cells });
  for (const cell of row.cells) writeCell(group, cells, { type: "end" }, cell);
  return node;
}

function tableOrigins<T>(before: readonly T[], after: readonly T[], name: string) {
  const consumed = new Set<number>();
  const origins = after.map((value) => {
    const candidates = before
      .map((item, index) => ({ item, index }))
      .filter(
        ({ item, index }) => !consumed.has(index) && JSON.stringify(item) === JSON.stringify(value),
      );
    if (candidates.length !== 1) return null;
    consumed.add(candidates[0]!.index);
    return candidates[0]!.index;
  });
  if (before.length !== after.length) {
    const retained = origins.filter((origin) => origin !== null).length;
    if (retained !== Math.min(before.length, after.length))
      throw new Error(`Unsupported table ${name} insertion or removal`);
    const retainedOrigins = origins.filter((origin): origin is number => origin !== null);
    if (retainedOrigins.some((origin, index) => index > 0 && origin < retainedOrigins[index - 1]!))
      throw new Error(`Ambiguous table ${name} reorder`);
    return origins;
  }
  if (origins.every((origin) => origin !== null)) return origins;
  const displaced = origins.some((origin, index) => origin !== null && origin !== index);
  if (displaced) throw new Error(`Ambiguous table ${name} reorder`);
  return after.map((_, index) => index);
}

function moveTableEntries<RootSetMember>(
  group: MapPlanGroup<RootSetMember>,
  target: Token,
  entries: readonly { id: Token; positionId: Token }[],
  origins: readonly (number | null)[],
) {
  if (
    origins.some((origin) => origin === null) ||
    origins.every((origin, index) => origin === index)
  )
    return;
  const order: { id: NodeTarget; positionId: Placement }[] = [...entries];
  for (const [index, origin] of origins.entries()) {
    const entry = entries[origin!]!;
    const current = order.indexOf(entry);
    if (current === index) continue;
    const moved = group.tree.move({
      target,
      node: entry.id,
      parent: null,
      at: index === 0 ? { type: "start" } : { type: "after", anchor: order[index - 1]!.positionId },
    });
    order.splice(current, 1);
    order.splice(index, 0, moved);
  }
}

function updateTable<RootSetMember>(
  group: MapPlanGroup<RootSetMember>,
  state: EditorState,
  id: string,
  before: TableContent,
  after: TableContent,
  writes: PlannedTextWrite[],
) {
  const block = required(state.blocks, id);
  const table = required(state.tables, id);
  if (JSON.stringify(before.columnWidths) !== JSON.stringify(after.columnWidths))
    group.map.assign({
      target: block.map,
      key: "columnWidths",
      value: after.columnWidths.map((width) => width ?? null),
    });
  for (const key of ["headerRows", "headerCols"] as const) {
    if (before[key] === after[key]) continue;
    if (after[key] === undefined) group.map.retract({ target: block.map, key });
    else group.map.assign({ target: block.map, key, value: after[key] });
  }
  const rowOrigins = tableOrigins(before.rows, after.rows, "row");
  moveTableEntries(group, table.ref, table.rows, rowOrigins);
  const rowPositions = new Map<number, Placement>(
    table.rows.map((row, index) => [index, row.positionId]),
  );
  for (const [rowIndex, oldIndex] of rowOrigins.entries()) {
    if (oldIndex === null) {
      const row = appendRow(
        group,
        table.ref,
        rowIndex === 0
          ? { type: "start" }
          : { type: "after", anchor: rowPositions.get(rowIndex - 1)! },
        after.rows[rowIndex]!,
      );
      rowPositions.set(rowIndex, row.positionId);
      continue;
    }
    const oldRow = before.rows[oldIndex]!;
    const nextRow = after.rows[rowIndex]!;
    const row = table.rows[oldIndex]!;
    const cellOrigins = tableOrigins<Cell>(oldRow.cells as Cell[], nextRow.cells as Cell[], "cell");
    moveTableEntries(group, row.tree, row.cells, cellOrigins);
    const cellPositions = new Map<number, Placement>(
      row.cells.map((cell, index) => [index, cell.positionId]),
    );
    for (const [cellIndex, oldCellIndex] of cellOrigins.entries()) {
      if (oldCellIndex === null) {
        const cell = writeCell(
          group,
          row.tree,
          cellIndex === 0
            ? { type: "start" }
            : { type: "after", anchor: cellPositions.get(cellIndex - 1)! },
          nextRow.cells[cellIndex]!,
        );
        cellPositions.set(cellIndex, cell.positionId);
        continue;
      }
      const oldCell = oldRow.cells[oldCellIndex]!;
      const nextCell = nextRow.cells[cellIndex]!;
      const cell = row.cells[oldCellIndex]!;
      updateText(
        group,
        `${id}/row/${oldIndex}/cell/${oldCellIndex}`,
        cell.text,
        inlineCell(oldCell),
        inlineCell(nextCell),
        writes,
      );
      const oldStyled = !Array.isArray(oldCell);
      const nextStyled = !Array.isArray(nextCell);
      const oldProps = (oldStyled ? oldCell.props : {}) as Record<
        string,
        string | number | boolean | undefined
      >;
      const nextProps = (nextStyled ? nextCell.props : {}) as Record<
        string,
        string | number | boolean | undefined
      >;
      let propsChanged = false;
      for (const key of new Set([...Object.keys(oldProps), ...Object.keys(nextProps)])) {
        if (oldProps[key] === nextProps[key]) continue;
        propsChanged = true;
        if (nextProps[key] === undefined)
          group.map.retract({ target: cell.map, key: "prop:" + key });
        else group.map.assign({ target: cell.map, key: "prop:" + key, value: nextProps[key]! });
      }
      if (oldStyled !== nextStyled || (nextStyled && propsChanged))
        group.map.assign({ target: cell.map, key: "styledCell", value: nextStyled });
    }
    const retainedCells = new Set(
      cellOrigins.filter((origin): origin is number => origin !== null),
    );
    for (let cellIndex = row.cells.length - 1; cellIndex >= 0; cellIndex--)
      if (!retainedCells.has(cellIndex))
        group.tree.retract({ target: row.tree, node: row.cells[cellIndex]!.id });
  }
  const retainedRows = new Set(rowOrigins.filter((origin): origin is number => origin !== null));
  for (let rowIndex = table.rows.length - 1; rowIndex >= 0; rowIndex--)
    if (!retainedRows.has(rowIndex))
      group.tree.retract({ target: table.ref, node: table.rows[rowIndex]!.id });
}

/**
 * The previous sibling of `id` among blocks satisfying `keep`, or `null` at the start of its
 * parent. Sibling order comes from the editor's own document, never from the field's current
 * order: the editor may not yet show blocks another writer placed, and a placement expressed
 * against the field's order would move this writer's blocks around them.
 */
function previousSibling(
  siblings: ReadonlyMap<string | null, readonly string[]>,
  entry: EditorBlockEntry,
  id: string,
  keep: (sibling: string) => boolean,
): string | null {
  const order = siblings.get(entry.parent) ?? [];
  for (let at = order.indexOf(id) - 1; at >= 0; at -= 1) {
    if (keep(order[at]!)) return order[at]!;
  }
  return null;
}

function siblingOrders(blocks: EditorDocumentBlocks) {
  const siblings = new Map<string | null, string[]>();
  for (const [id, entry] of blocks) {
    const order = siblings.get(entry.parent) ?? [];
    order[entry.index] = id;
    siblings.set(entry.parent, order);
  }
  return siblings;
}

export function authorEditorTransaction<RootSetMember>(
  group: MapPlanGroup<RootSetMember>,
  state: EditorState,
  transaction: EditorTransaction,
  before: EditorDocumentBlocks,
  after: EditorDocumentBlocks,
): EditorGroupResult<PlannedTextWrite["write"]> {
  const writes: PlannedTextWrite[] = [];
  if (!transaction.docChanged) return { texts: writes };
  const tree = requiredTree(state);
  const planned = new Map<string, { id: NodeTarget; positionId: Placement }>();
  const beforeOrders = siblingOrders(before);
  const afterOrders = siblingOrders(after);
  const retained = (id: string) => before.has(id) && after.has(id) && state.blocks.has(id);
  const nodeOf = (id: string) => planned.get(id)?.id ?? required(state.blocks, id).id;
  const placementAfter = (entry: EditorBlockEntry, id: string) => {
    const previous = previousSibling(afterOrders, entry, id, () => true);
    return previous === null
      ? { type: "start" as const }
      : {
          type: "after" as const,
          anchor: planned.get(previous)?.positionId ?? required(state.blocks, previous).positionId,
        };
  };
  for (const [id, entry] of after) {
    const existing = state.blocks.get(id);
    const parent = entry.parent === null ? null : nodeOf(entry.parent);
    if (!existing) {
      writeBlock(group, tree, parent, placementAfter(entry, id), entry.block, planned);
      continue;
    }
    const prior = before.get(id);
    const moved =
      !prior ||
      prior.parent !== entry.parent ||
      previousSibling(beforeOrders, prior, id, retained) !==
        previousSibling(afterOrders, entry, id, retained);
    if (!moved) continue;
    planned.set(
      id,
      group.tree.move({
        target: tree,
        node: existing.id,
        parent,
        at: placementAfter(entry, id),
      }),
    );
    existing.parent = entry.parent;
  }
  for (const [id, entry] of before) {
    if (after.has(id) || (entry.parent !== null && !after.has(entry.parent))) continue;
    group.tree.retract({ target: tree, node: required(state.blocks, id).id });
  }
  for (const [id, entry] of after) {
    const old = before.get(id);
    const binding = state.blocks.get(id);
    if (!old || !binding || old.block === entry.block) continue;
    if (old.block.type !== entry.block.type)
      group.map.assign({ target: binding.map, key: "type", value: entry.block.type });
    const oldProps = old.block.props as Record<string, unknown>;
    const newProps = entry.block.props as Record<string, unknown>;
    for (const key of new Set([...Object.keys(oldProps), ...Object.keys(newProps)])) {
      if (oldProps[key] === newProps[key]) continue;
      if (newProps[key] === undefined)
        group.map.retract({ target: binding.map, key: `prop:${key}` });
      else if (newProps[key] !== undefined)
        group.map.assign({
          target: binding.map,
          key: `prop:${key}`,
          value: newProps[key] as string | number | boolean,
        });
    }
    if (Array.isArray(old.block.content) && Array.isArray(entry.block.content))
      updateText(
        group,
        id,
        required(state.texts, id),
        old.block.content,
        entry.block.content,
        writes,
      );
    else if (
      (old.block.content as { type?: string } | undefined)?.type === "tableContent" &&
      (entry.block.content as { type?: string } | undefined)?.type === "tableContent"
    )
      updateTable(
        group,
        state,
        id,
        old.block.content as TableContent,
        entry.block.content as TableContent,
        writes,
      );
    else if (JSON.stringify(old.block.content) !== JSON.stringify(entry.block.content))
      replaceContent(group, binding.map, entry.block);
  }
  return { texts: writes };
}

/**
 * Bind the scalars an authored group wrote, from its result: the retracted scalars leave the
 * binding and the write's scalars take their place, each addressed by the write's operation and
 * its offset — what a read of the text would hand back, without reading it.
 */
export function spliceEditorTextBindings(state: EditorState, result: EditorGroupResult): void {
  for (const { key, prefix, removed, count, write } of result.texts) {
    const binding = state.texts.get(key);
    if (!binding) continue;
    const inserted =
      write === null
        ? []
        : Array.from({ length: count }, (_, offset) => ({
            operationId: write,
            scalarOffset: offset,
          }));
    binding.scalars.splice(prefix, removed, ...inserted);
  }
}
