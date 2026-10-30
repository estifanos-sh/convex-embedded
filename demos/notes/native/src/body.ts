import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { image as storeImage } from "$local/attachments";
import type { FunctionReturnType } from "convex/server";
import { ConvexError, type Value } from "convex/values";
import type { ComponentRef } from "react";
import type { TextInput } from "react-native";

import { client } from "./client";
import { device, type Picked } from "./device";
import type { DocumentSaveState } from "./status";

import { lists, paragraph, shortcuts, solid, turned, type Kind, type Props } from "../../lib/kinds";
import { Pages } from "../../lib/pages";
import { clipped, mapped, scalarAt, typed, utf16, type Rich } from "../../lib/rich";
import { Signal } from "../../lib/signal";
import { Title } from "../../lib/title";

export type Row = FunctionReturnType<typeof api.documents.blocks>["page"][number];
export type BlockId = Id<"blocks">;
type Input = ComponentRef<typeof TextInput>;
type Caret = { start: number; end: number };

/**
 * A block where the list shows it: how deep, under which parent, and its number in a list; or an
 * image this device is storing, where its block will stand. `key` is the id the block was first
 * shown under, kept while its row is refiled under its hosted id.
 */
export type Entry =
  | {
      kind: "block";
      id: BlockId;
      key: string;
      parent: BlockId | null;
      depth: number;
      number: number;
    }
  | { kind: "upload"; id: string; key: string; depth: number; upload: Upload };

/**
 * What a block's row renders: its row as last read, the rich text its input shows, and a count
 * that moves when the input must be told its text again although the text did not change.
 */
export type View = { readonly row: Row; readonly rich: Rich; readonly epoch: number };

/** The slash menu (a `/` typed at `start` of a block) or the menu that turns blocks into a kind. */
export type Menu =
  | { mode: "slash"; id: BlockId; start: number; query: string }
  | { mode: "turn"; ids: readonly BlockId[] };

/**
 * A block held by its handle: whether it has moved, and the entry it would land after (null:
 * first; undefined: where it is).
 */
export type Drag = { id: BlockId; moved: boolean; after: BlockId | null | undefined };

/**
 * Blocks a page reads at once. A keystroke re-answers its row's whole page, so a smaller page costs
 * less a key and a first open more round trips; 64 is the other demos' page.
 */
const PAGE = 64;
const FILES = "/__convex_embedded/file/";

/** The token a block's file address names, or undefined for an address of its own. */
export function fileToken(url: string): string | undefined {
  return url.startsWith(FILES) ? decodeURIComponent(url.slice(FILES.length)) : undefined;
}

/** Where the cursor stands after an input went from `base` to `next`: the end of what changed. */
function cursorAfter(base: string, next: string): number {
  let prefix = 0;
  while (prefix < base.length && prefix < next.length && base[prefix] === next[prefix]) prefix++;
  let suffix = 0;
  while (
    suffix + prefix < base.length &&
    suffix + prefix < next.length &&
    base[base.length - suffix - 1] === next[next.length - suffix - 1]
  )
    suffix++;
  return next.length - suffix;
}

function spanOf({ start, end }: Caret): string | null {
  return start === end ? null : `${start}:${end}`;
}

function sameProps(left: Props, right: Props): boolean {
  const keys = Object.keys(left);
  if (keys.length !== Object.keys(right).length) return false;
  return keys.every((key) => Object.is(left[key], right[key]));
}

function sameRich(left: Rich, right: Rich): boolean {
  if (left === right) return true;
  if (left.text !== right.text || left.marks.length !== right.marks.length) return false;
  return left.marks.every((mark, at) => {
    const other = right.marks[at];
    return (
      other !== undefined &&
      mark.from === other.from &&
      mark.to === other.to &&
      mark.key === other.key &&
      Object.is(mark.value, other.value)
    );
  });
}

/** Whether two reads of a row stand in the list alike: its type, its number's start, its children. */
function sameStanding(left: Row, right: Row): boolean {
  const was = left.children.blocks ?? [];
  const now = right.children.blocks ?? [];
  return (
    left.type === right.type &&
    left.props.start === right.props.start &&
    was.length === now.length &&
    was.every((id, at) => id === now[at])
  );
}

/** What a refusal says to the person: its block function's code, or the error's message. */
function message(error: unknown): string {
  if (error instanceof ConvexError) {
    const data: unknown = error.data;
    if (typeof data === "object" && data !== null && "code" in data) {
      if (data.code === "NOT_FOUND") return "Another writer deleted that block.";
      if (data.code === "MOVED") return "Another writer changed that block first.";
      if (data.code === "CYCLE") return "A block cannot move under itself.";
      if (typeof data.code === "string") return data.code;
    }
  }
  return error instanceof Error ? error.message : String(error);
}

/**
 * One block: its row as last read, the rich text its input shows, and its keystroke writer. A
 * keystroke is one `blocks:type`, the latest text winning while one is in flight ({@link Title}).
 */
export class Block {
  /** The id the block was first read under: its key while its row is refiled. */
  readonly key: string;
  row: Row;
  /** The id the row was read under before its last read: its minted id once it is refiled. */
  minted: BlockId;
  input: Input | null = null;
  /** The input's selection in UTF-16 units, as it last reported it. */
  selection: Caret = { start: 0, end: 0 };
  /** A selection to place once the input has rendered the text it maps into. */
  placing: Caret | undefined;
  failed = false;
  readonly writer: Title;
  readonly view: Signal<View>;

  constructor(row: Row) {
    this.key = row._id;
    this.minted = row._id;
    this.row = row;
    this.view = new Signal<View>({ row, rich: row.content, epoch: 0 });
    this.writer = new Title(
      ({ base, next }) =>
        client.mutation(api.blocks.type, {
          id: this.id,
          text: next,
          ...(base === undefined ? {} : { base }),
        }),
      row.content.text,
    );
  }

  get id(): BlockId {
    return this.row._id;
  }

  get text(): string {
    return this.view.get().rich.text;
  }

  get rich(): Rich {
    return this.view.get().rich;
  }

  /** The input now shows `next`: its marks follow the text at once, and the edit is written. */
  type(next: string): Promise<void> {
    const view = this.view.get();
    this.view.write({ ...view, rich: typed(view.rich, view.rich.text, next) });
    this.failed = false;
    return this.writer.type(next).then(
      () => {
        if (!this.writer.pending) this.read(this.row, true);
      },
      (error: unknown) => {
        this.failed = true;
        throw error;
      },
    );
  }

  /**
   * The row as read: its text shown unless a keystroke is still to be written (the row may answer
   * a state before that write; once the last write resolves the latest row answers at or after it,
   * `docs/spec/mutations/settlement.yaml, Answered`), the cursor kept on its character through what
   * another writer changed.
   */
  read(row: Row, again = false): void {
    if (row === this.row && !again) return;
    if (row._id !== this.row._id) this.minted = this.row._id;
    this.row = row;
    this.writer.read(row.content.text);
    const view = this.view.get();
    const rich = this.writer.pending || this.failed ? view.rich : row.content;
    const kind =
      view.row.type === row.type &&
      sameProps(view.row.props, row.props) &&
      view.row.table === row.table;
    if (kind && sameRich(view.rich, rich)) return;
    if (rich.text !== view.rich.text && this.input?.isFocused() === true) {
      const { start, end } = this.selection;
      this.placing = {
        start: mapped(rich.text, view.rich.text, start),
        end: mapped(rich.text, view.rich.text, end),
      };
    }
    this.view.write({
      row: kind ? view.row : row,
      rich: sameRich(view.rich, rich) ? view.rich : rich,
      epoch: view.epoch,
    });
  }

  /** The input shows text it was not given (a paste taken as blocks): it is told its text again. */
  reset(): void {
    const view = this.view.get();
    this.view.write({ ...view, epoch: view.epoch + 1 });
  }

  /** Puts the cursor at `start` to `end` of the input's text. */
  place(start: number, end = start): void {
    this.selection = { start, end };
    this.placing = undefined;
    this.input?.setSelection(start, end);
  }
}

/**
 * An image being stored on the device: shown at once from the picked file where it will stand,
 * its failure kept on it, never dropped, until a retry stores it.
 */
export class Upload {
  readonly state = new Signal<{ phase: "storing" } | { phase: "failed"; error: string }>({
    phase: "storing",
  });

  constructor(
    private readonly body: Body,
    readonly picked: Picked,
    public after: BlockId | null,
    public parent: BlockId | null,
  ) {}

  /**
   * Stores the bytes with `ctx.storage` and places the image block in one local action
   * (`local/attachments:image`), offline included: the device uploads the file before the
   * block's replay reaches the deployment.
   */
  async store(): Promise<void> {
    this.state.write({ phase: "storing" });
    const { picked } = this;
    let id: string;
    try {
      const bytes = device.bytes(picked.path);
      id = await client.action(storeImage, {
        bytes: bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength),
        contentType: picked.contentType,
        documentId: this.body.documentId,
        name: picked.name,
        token: picked.token,
        parent: this.parent,
        after: this.after,
        width: picked.width,
        height: picked.height,
      });
    } catch (error) {
      this.state.write({ phase: "failed", error: message(error) });
      return;
    }
    this.body.stored(this, id);
  }

  /** What the upload names under `minted` now names `hosted`. */
  moved(minted: BlockId, hosted: BlockId): void {
    if (this.after === minted) this.after = hosted;
    if (this.parent === minted) this.parent = hosted;
  }
}

/**
 * A document's body as its rows of blocks, each shown by its own text input and written by the
 * block functions (`demos/notes/convex/blocks.ts`): a keystroke is one `blocks:type` of its block,
 * and Enter, Backspace at a block's start, indenting, moving and formatting are each one intent
 * that function carries out on the rows. The editor renders what the rows hold and keeps the
 * cursor; it never computes placement itself.
 */
export class Body {
  readonly entries = new Signal<readonly Entry[]>([]);
  readonly loaded = new Signal(false);
  /** Whether every page of the blocks answered, so the entries are the whole body, not a prefix of it. */
  readonly whole = new Signal(false);
  readonly focused = new Signal<BlockId | null>(null);
  /** The focused block's selection while it spans characters, which the formatting bar shows for. */
  readonly range = new Signal<string | null>(null);
  readonly menu = new Signal<Menu | null>(null);
  readonly selected = new Signal<ReadonlySet<BlockId>>(new Set());
  readonly drag = new Signal<Drag | null>(null);
  /** The toggles whose children are hidden. */
  readonly folded = new Signal<ReadonlySet<BlockId>>(new Set());
  readonly viewing = new Signal<{ uri: string; aspect: number } | null>(null);
  readonly saving = new Signal<DocumentSaveState>("saved");
  readonly failure = new Signal<string | null>(null);
  readonly refused = new Signal<unknown>(undefined);
  /** The picked images this device stored, by token, shown before storage answers. */
  readonly previews = new Map<string, string>();
  /** Each shown entry's height, as its row last laid out, which a drag measures against. */
  readonly heights = new Map<string, number>();
  /** Scrolls the list to an entry the cursor moves into. */
  reveal: ((index: number) => void) | undefined;

  readonly #blocks = new Map<BlockId, Block>();
  /** The id a mutation answered, waiting for a page to disclose its row. */
  readonly #disclosed = new Map<BlockId, () => void>();
  /** The blocks this device made, each watched for the id it is filed under once its insert settles. */
  readonly #made = new Map<
    BlockId,
    { stop: () => void; answer: () => BlockId | null | undefined; block?: Block }
  >();
  #order: readonly BlockId[] | undefined;
  /** The pages the rows were last read from, each the same array while none of its rows moved. */
  #read: readonly (readonly Row[])[] | undefined;
  /** The page each row is read from: the first that holds it, as a row can stand in two a moment. */
  readonly #home = new Map<BlockId, number>();
  #index = new Map<string, number>();
  #uploads: Upload[] = [];
  #serial: Promise<unknown> = Promise.resolve();
  #running = 0;
  #focusing: { id: BlockId; caret: Caret } | undefined;
  #copied: Row[] = [];
  readonly #pages: Pages<Row>;
  readonly #stops: (() => void)[] = [];

  private constructor(readonly documentId: Id<"documents">) {
    this.#pages = new Pages(
      (paginationOpts) =>
        client.watchQuery(api.documents.blocks, { id: documentId, paginationOpts }),
      PAGE,
    );
  }

  /**
   * Holds the document's order, its meta row and its blocks' pages, and shows the blocks once the
   * order and the first page answered, each later page growing them as it lands: every blocks
   * mutation finds the document by its meta row, which a device run sees only while a query
   * discloses it.
   */
  static open(documentId: Id<"documents">): Body {
    const body = new Body(documentId);
    const outline = client.watchQuery(api.documents.outline, { id: documentId });
    const readOutline = (): void => {
      try {
        const order = outline.localQueryResult();
        if (order === undefined || order === body.#order) return;
        body.#order = order;
      } catch (error) {
        body.refused.write(error);
        return;
      }
      body.#whole();
    };
    const meta = client.watchQuery(api.meta.get, { id: documentId });
    body.#stops.push(
      meta.onUpdate(() => undefined),
      outline.onUpdate(readOutline),
      body.#pages.subscribe(() => body.#paged()),
    );
    readOutline();
    return body;
  }

  close(): void {
    for (const stop of this.#stops.splice(0)) stop();
    for (const made of this.#made.values()) made.stop();
    this.#made.clear();
    this.#pages.close();
  }

  block(id: BlockId): Block | undefined {
    return this.#blocks.get(id);
  }

  /**
   * The pages as they answered: a keystroke edits one row of one page, which keeps every other
   * page the same array, so only the pages that moved are read, and the list is walked again only
   * when a row's place in it changed. A row that joined, left or moved between pages reads them all.
   */
  #paged(): void {
    const { pages, status, error } = this.#pages.snapshot;
    if (error !== undefined) return this.refused.write(error);
    if (status === "CanLoadMore") {
      this.#pages.loadMore();
      return;
    }
    if (status === "LoadingFirstPage") return;
    const grew = status === "Exhausted" && !this.whole.get();
    this.whole.write(status === "Exhausted");
    const before = this.#read;
    this.#read = pages;
    if (grew || before === undefined || this.#order === undefined || pages.length !== before.length)
      return this.#whole();
    let placed = false;
    for (const [at, page] of pages.entries()) {
      const was = before[at];
      if (page === was) continue;
      if (was === undefined || page.length !== was.length) return this.#whole();
      for (const [index, row] of page.entries())
        if (row._id !== was[index]?._id) return this.#whole();
      for (const row of page) {
        const block = this.#blocks.get(row._id);
        if (block === undefined) return this.#whole();
        if (this.#home.get(row._id) !== at || block.row === row) continue;
        if (!sameStanding(block.row, row)) placed = true;
        block.read(row);
      }
    }
    if (placed) this.#walk();
  }

  /**
   * Every row of the pages, each once, read whole once both reads answered: each from the pages'
   * latest answer, never a copy kept from an earlier one, which the writes since would have outdated.
   */
  #whole(): void {
    const pages = this.#read;
    if (this.#order === undefined || pages === undefined) return;
    this.#home.clear();
    for (const [at, page] of pages.entries())
      for (const row of page) if (!this.#home.has(row._id)) this.#home.set(row._id, at);
    const rows = pages.flatMap((page, at) => page.filter((row) => this.#home.get(row._id) === at));
    const held = new Set<BlockId>(rows.map((row) => row._id));
    const refiled = this.#refiled(held);
    for (const row of rows) {
      const block = this.#blocks.get(row._id) ?? refiled.get(row._id);
      if (block === undefined) this.#blocks.set(row._id, new Block(row));
      else {
        this.#blocks.set(row._id, block);
        block.read(row);
      }
    }
    for (const id of this.#blocks.keys()) {
      if (held.has(id)) continue;
      this.#blocks.delete(id);
      if (this.focused.get() === id) this.focused.write(null);
    }
    for (const [hosted, block] of refiled) this.#moved(block.minted, hosted);
    for (const [id, resolve] of this.#disclosed) {
      if (!held.has(id)) continue;
      this.#disclosed.delete(id);
      resolve();
    }
    this.#walk();
    const selected = this.selected.get();
    if ([...selected].some((id) => !held.has(id)))
      this.selected.write(new Set([...selected].filter((id) => held.has(id))));
    this.loaded.write(true);
  }

  /**
   * The blocks whose rows this device inserted and the deployment has settled: the store refiles
   * such a row under its hosted id in one transaction (`docs/spec/storage/ids.md, Settled`), and
   * `documents:block` answers the id a minted one is filed under now, so the block keeps its input,
   * its text and its place.
   */
  #refiled(held: ReadonlySet<BlockId>): Map<BlockId, Block> {
    const refiled = new Map<BlockId, Block>();
    for (const [minted, made] of this.#made) {
      made.block = this.#blocks.get(minted) ?? made.block;
      const now = made.answer();
      if (now === undefined || now === minted) continue;
      if (now !== null && !held.has(now)) continue;
      made.stop();
      this.#made.delete(minted);
      if (now !== null && made.block !== undefined) refiled.set(now, made.block);
    }
    return refiled;
  }

  /** Follows the block `id`, which this device made, until the id it is filed under changes. */
  #follow(id: BlockId): BlockId {
    if (!id.includes("|") || this.#made.has(id)) return id;
    const query = client.watchQuery(api.documents.block, { id });
    const stop = query.onUpdate(() => this.#whole());
    this.#made.set(id, { stop, answer: () => query.localQueryResult() });
    return id;
  }

  /** What the body held under `minted` now names `hosted`. */
  #moved(minted: BlockId, hosted: BlockId): void {
    if (this.#focusing?.id === minted) this.#focusing = { ...this.#focusing, id: hosted };
    if (this.focused.get() === minted) this.focused.write(hosted);
    const folded = this.folded.get();
    if (folded.has(minted))
      this.folded.write(new Set([...folded].map((id) => (id === minted ? hosted : id))));
    const menu = this.menu.get();
    if (menu?.mode === "slash" && menu.id === minted) this.menu.write({ ...menu, id: hosted });
    const selected = this.selected.get();
    if (selected.has(minted))
      this.selected.write(new Set([...selected].map((id) => (id === minted ? hosted : id))));
    for (const upload of this.#uploads) upload.moved(minted, hosted);
  }

  /**
   * Settles once the document's pages hold the row `id`: a mutation argument may name a row the
   * device holds, and the id a mutation returns is held only once a page discloses it.
   */
  #held(id: BlockId): Promise<void> {
    if (this.#blocks.has(id)) return Promise.resolve();
    return new Promise((resolve) => this.#disclosed.set(id, resolve));
  }

  /**
   * The entries the order and the rows spell, each kept as it was while nothing about it changed.
   * A block whose row is held but which no order reaches stays where it stood: the outline and the
   * pages answer apart, so a row moved or refiled reads for a moment as under no order, and dropping
   * it would take its input, and the cursor, out of the list.
   *
   * While pages are still loading the entries are the order's prefix up to the first block no page
   * has answered yet, as a paginated list is the prefix of its loaded pages: a block missing inside
   * what the list already shows (one just inserted, whose row lands in the last page) is skipped
   * until its row lands, and the first missing past the last shown entry ends the walk.
   */
  #walk(): void {
    const order = this.#order;
    if (order === undefined) return;
    const was = this.entries.get();
    const whole = this.whole.get();
    let last: string | undefined;
    for (let at = was.length - 1; at >= 0 && last === undefined; at--)
      if (was[at]?.kind === "block") last = was[at]?.key;
    let passed = last === undefined;
    let ended = false;
    let missing: number | undefined;
    const previous = new Map(was.map((entry) => [entry.key, entry]));
    const walked: Entry[] = [];
    const seen = new Set<BlockId>();
    const hidden = new Set<BlockId>();
    const folded = this.folded.get();
    const uploads = (after: BlockId | null, depth: number) => {
      for (const upload of this.#uploads) {
        if (upload.after !== after) continue;
        const key = upload.picked.token;
        const kept = previous.get(key);
        walked.push(
          kept?.kind === "upload" && kept.depth === depth
            ? kept
            : { kind: "upload", id: key, key, depth, upload },
        );
      }
    };
    const hide = (ids: readonly BlockId[]) => {
      for (const id of ids) {
        if (hidden.has(id)) continue;
        hidden.add(id);
        hide(this.#blocks.get(id)?.row.children.blocks ?? []);
      }
    };
    const walk = (ids: readonly BlockId[], parent: BlockId | null, depth: number) => {
      let number = 0;
      for (const id of ids) {
        if (ended) return;
        const block = this.#blocks.get(id);
        if (block === undefined && !whole) {
          missing ??= walked.length;
          ended = passed;
          if (ended) return;
        }
        if (block === undefined || seen.has(id)) continue;
        seen.add(id);
        const { row, key } = block;
        if (key === last) passed = true;
        const start = row.props.start;
        number =
          row.type !== "numberedListItem"
            ? 0
            : number !== 0
              ? number + 1
              : typeof start === "number"
                ? start
                : 1;
        const kept = previous.get(key);
        walked.push(
          kept?.kind === "block" &&
            kept.id === id &&
            kept.parent === parent &&
            kept.depth === depth &&
            kept.number === number
            ? kept
            : { kind: "block", id, key, parent, depth, number },
        );
        uploads(id, depth);
        const children = row.children.blocks ?? [];
        if (row.type === "toggleListItem" && folded.has(id)) hide(children);
        else walk(children, id, depth + 1);
      }
    };
    uploads(null, 0);
    walk(order, null, 0);
    if (!passed && missing !== undefined) walked.length = missing;
    const next = this.#kept(was, walked, seen, hidden);
    if (next.length === was.length && next.every((entry, at) => entry === was[at])) return;
    this.#index = new Map(next.map((entry, at) => [entry.id, at]));
    this.entries.write(next);
  }

  #kept(
    current: readonly Entry[],
    next: Entry[],
    seen: ReadonlySet<BlockId>,
    hidden: ReadonlySet<BlockId>,
  ): Entry[] {
    const blocks = new Map<string, Block>();
    for (const block of this.#blocks.values()) blocks.set(block.key, block);
    const after = new Map<string | undefined, Entry[]>();
    let anchor: string | undefined;
    for (const entry of current) {
      if (entry.kind === "upload") continue;
      const block = blocks.get(entry.key);
      if (block === undefined || hidden.has(block.id)) continue;
      if (seen.has(block.id)) {
        anchor = block.id;
        continue;
      }
      const list = after.get(anchor) ?? [];
      list.push({ ...entry, id: block.id });
      after.set(anchor, list);
    }
    if (after.size === 0) return next;
    const kept = [...(after.get(undefined) ?? [])];
    for (const entry of next) kept.push(entry, ...(after.get(entry.id) ?? []));
    return kept;
  }

  toggle(id: BlockId): void {
    const next = new Set(this.folded.get());
    if (!next.delete(id)) next.add(id);
    this.folded.write(next);
    this.#walk();
  }

  #entry(id: BlockId): Extract<Entry, { kind: "block" }> | undefined {
    const at = this.#index.get(id);
    const entry = at === undefined ? undefined : this.entries.get()[at];
    return entry?.kind === "block" ? entry : undefined;
  }

  /** The block before `id` in the list that holds text. */
  #previous(id: BlockId): Block | undefined {
    const entries = this.entries.get();
    for (let at = (this.#index.get(id) ?? 0) - 1; at >= 0; at--) {
      const entry = entries[at];
      if (entry?.kind !== "block") continue;
      const block = this.#blocks.get(entry.id);
      if (block !== undefined && !solid.has(block.row.type)) return block;
    }
    return undefined;
  }

  /** The row registered its input: a cursor waiting for it lands now. */
  attach(block: Block, input: Input | null): void {
    block.input = input;
    const focusing = this.#focusing;
    if (input === null || focusing?.id !== block.id) return;
    this.#focusing = undefined;
    input.focus();
    block.place(focusing.caret.start, focusing.caret.end);
  }

  /** Moves the cursor into `id` at `start` to `end`, once its row shows it. */
  focus(id: BlockId, start: number, end = start): void {
    const block = this.#blocks.get(id);
    if (block?.input) {
      this.#focusing = undefined;
      block.input.focus();
      block.place(start, end);
      return;
    }
    this.#focusing = { id, caret: { start, end } };
    const index = this.#index.get(id);
    if (index !== undefined) this.reveal?.(index);
  }

  focusedBlock(): Block | undefined {
    const id = this.focused.get();
    return id === null ? undefined : this.#blocks.get(id);
  }

  selectionChanged(block: Block, selection: Caret): void {
    block.selection = selection;
    if (this.focused.get() === block.id) this.range.write(spanOf(selection));
  }

  focusChanged(block: Block, focused: boolean): void {
    if (focused) {
      this.focused.write(block.id);
      this.range.write(spanOf(block.selection));
      if (this.selected.get().size > 0) this.selected.write(new Set());
    } else if (this.focused.get() === block.id) {
      this.focused.write(null);
      this.range.write(null);
      const menu = this.menu.get();
      if (menu?.mode === "slash" && menu.id === block.id) this.menu.write(null);
    }
  }

  /** Runs one write, settling the save state and recording a refusal. */
  #track<T>(write: Promise<T>): Promise<T | undefined> {
    this.#running++;
    if (this.saving.get() !== "error") this.saving.write("queued");
    return write.then(
      (value) => {
        if (--this.#running === 0 && this.failure.get() === null) this.saving.write("saved");
        return value;
      },
      (error: unknown) => {
        this.#running--;
        this.failure.write(message(error));
        this.saving.write("error");
        return undefined;
      },
    );
  }

  /** Runs `run` after every keystroke and intent before it, its refusal shown if it fails. */
  #intent<T>(run: () => Promise<T>): Promise<T | undefined> {
    const typing = [...this.#blocks.values()]
      .filter((block) => block.writer.pending)
      .map((block) => block.writer.settled.catch(() => undefined));
    const next = this.#serial.then(() => Promise.all(typing)).then(run);
    this.#serial = next.catch(() => undefined);
    return this.#track(next);
  }

  retry(): void {
    this.failure.write(null);
    this.saving.write("saved");
    for (const block of this.#blocks.values())
      if (block.failed) void this.#track(block.type(block.text));
  }

  /** A keystroke: the input of `block` now shows `next`. */
  typed(block: Block, next: string): void {
    const base = block.text;
    if (next === base) return;
    const code = block.row.type === "codeBlock";
    if (next.includes("\n") && !code) {
      this.#paste(block, base, next);
      return;
    }
    const cursor = cursorAfter(base, next);
    if (!code && next.length === base.length + 1 && next[cursor - 1] === "\t") {
      // A hardware keyboard's Tab reaches a multiline input as a typed tab: it indents instead.
      block.reset();
      this.indent(block.id);
      return;
    }
    void this.#track(block.type(next));
    if (!this.#shortcut(block, next, cursor)) this.#slashed(block, next, cursor);
  }

  /**
   * Text with line breaks pasted into a block: what was copied here as blocks comes back as those
   * blocks; other lines each become a paragraph after it.
   */
  #paste(block: Block, base: string, next: string): void {
    const copied = this.#copied.map((row) => row.content.text).join("\n");
    const at = cursorAfter(base, next);
    let prefix = 0;
    while (prefix < base.length && base[prefix] === next[prefix]) prefix++;
    const inserted = next.slice(prefix, at);
    if (this.#copied.length > 0 && inserted === copied) {
      block.reset();
      void this.#insertRows(block.id, this.#copied);
      return;
    }
    const [first = "", ...rest] = next.split("\n");
    void this.#track(block.type(first));
    void this.#insertRows(
      block.id,
      rest.map((text) => ({ type: "paragraph", props: paragraph, content: { text, marks: [] } })),
    );
  }

  #insertRows(
    after: BlockId,
    rows: readonly { type: string; props: Props; content: Rich }[],
  ): Promise<unknown> {
    const parent = this.#entry(after)?.parent ?? null;
    return this.#intent(async () => {
      let previous = after;
      for (const row of rows) {
        previous = this.#follow(
          await client.mutation(api.blocks.insert, {
            documentId: this.documentId,
            parent,
            after: previous,
            type: row.type,
            props: row.props,
            text: row.content.text,
          }),
        );
        await this.#held(previous);
        if (row.content.marks.length > 0)
          await client.mutation(api.blocks.edit, { id: previous, content: row.content });
      }
      this.focus(previous, this.#blocks.get(previous)?.text.length ?? 0);
    });
  }

  /**
   * A markdown shortcut typed at a paragraph's start: the block becomes its kind, the function
   * taking the prefix off its text.
   */
  #shortcut(block: Block, next: string, cursor: number): boolean {
    if (block.row.type !== "paragraph") return false;
    const prefix = next.slice(0, cursor);
    const kind = shortcuts.get(prefix);
    if (kind === undefined) return false;
    this.menu.write(null);
    this.#convert(block, kind.type, kind.props, prefix);
    return true;
  }

  /** A slash typed at a block's start or after a space opens the menu; anything else closes it. */
  #slashed(block: Block, next: string, cursor: number): void {
    const before = next.slice(0, cursor);
    const start = before.lastIndexOf("/");
    const query = start >= 0 ? before.slice(start + 1) : undefined;
    const open =
      query !== undefined &&
      (start === 0 || /\s/.test(before[start - 1] ?? "")) &&
      !/\s/.test(query);
    const menu = this.menu.get();
    if (!open) {
      if (menu?.mode === "slash") this.menu.write(null);
      return;
    }
    if (
      menu?.mode === "slash" &&
      menu.id === block.id &&
      menu.start === start &&
      menu.query === query
    )
      return;
    this.menu.write({ mode: "slash", id: block.id, start, query });
  }

  /** The type menu for the focused block, or for the selected blocks. */
  turn(): void {
    const selected = this.#chosen();
    const focused = this.focused.get();
    const ids = selected.length > 0 ? selected : focused === null ? [] : [focused];
    if (ids.length > 0) this.menu.write({ mode: "turn", ids });
  }

  /** The menu's choice: the slash and what follows it leave the block's text, or the blocks turn. */
  choose(kind: Kind): void {
    const menu = this.menu.get();
    this.menu.write(null);
    if (menu === null) return;
    if (menu.mode === "turn") {
      if (kind.type === "image") return void this.pick();
      void this.#intent(async () => {
        for (const id of menu.ids) await this.#setNow(id, kind.type, kind.props);
      });
      return;
    }
    const block = this.#blocks.get(menu.id);
    if (block === undefined) return;
    const text = block.text;
    const end = Math.min(block.selection.end, text.length);
    const strip = menu.start < end ? text.slice(menu.start, end) : "";
    if (kind.type === "image" || kind.type === "divider") {
      if (strip !== "") void this.#track(block.type(text.slice(0, menu.start) + text.slice(end)));
      if (kind.type === "image") return void this.pick();
      void this.#intent(async () => {
        this.#follow(
          await client.mutation(api.blocks.insert, {
            documentId: this.documentId,
            parent: this.#entry(block.id)?.parent ?? null,
            after: block.id,
            type: "divider",
            props: {},
            text: "",
          }),
        );
        this.focus(block.id, menu.start);
      });
      return;
    }
    if (menu.start === 0) {
      this.#convert(block, kind.type, kind.props, strip);
      return;
    }
    if (strip !== "") void this.#track(block.type(text.slice(0, menu.start) + text.slice(end)));
    this.set(block.id, kind.type, kind.props);
  }

  #props(id: BlockId, type: string, props: Props): Props {
    return turned(this.#blocks.get(id)?.row.props ?? {}, type, props);
  }

  #convert(block: Block, type: string, props: Props, strip: string): void {
    const full = this.#props(block.id, type, props);
    void this.#intent(() =>
      client.mutation(api.blocks.convert, { id: block.id, type, props: full, strip }),
    );
  }

  #setNow(id: BlockId, type: string, props: Props): Promise<null> {
    return client.mutation(api.blocks.set, { id, type, props: this.#props(id, type, props) });
  }

  set(id: BlockId, type: string, props: Props): void {
    void this.#intent(() => this.#setNow(id, type, props));
  }

  check(id: BlockId): void {
    const row = this.#blocks.get(id)?.row;
    if (row === undefined) return;
    void this.#intent(() =>
      client.mutation(api.blocks.set, {
        id,
        type: row.type,
        props: { ...row.props, checked: row.props.checked !== true },
      }),
    );
  }

  /** What Enter makes after `row`: a list continues its list, anything else is followed by a paragraph. */
  #next(row: Row): { type: string; props: Props } {
    if (!lists.has(row.type)) return { type: "paragraph", props: paragraph };
    return {
      type: row.type,
      props: row.type === "checkListItem" ? { ...row.props, checked: false } : row.props,
    };
  }

  /** Enter: an empty list item leaves its list, anything else splits at the cursor. */
  enter(block: Block): void {
    const { row, text } = block;
    this.menu.write(null);
    if (text === "" && lists.has(row.type)) {
      if ((this.#entry(block.id)?.depth ?? 0) > 0) this.outdent(block.id);
      else this.set(block.id, "paragraph", {});
      return;
    }
    const at = Math.min(block.selection.start, text.length);
    const rest = clipped(block.rich.marks, scalarAt(text, at), Number.MAX_SAFE_INTEGER);
    const tail = text.slice(at);
    void this.#intent(async () => {
      const created = this.#follow(
        await client.mutation(api.blocks.split, {
          id: block.id,
          at,
          next: this.#next(row),
          base: text,
        }),
      );
      this.focus(created, 0);
      if (rest.length === 0) return;
      await this.#held(created);
      await client.mutation(api.blocks.edit, {
        id: created,
        content: { text: tail, marks: rest },
      });
    });
  }

  /** Backspace at a block's start: a block other than a paragraph becomes one, a paragraph joins the one before. */
  backspace(block: Block): void {
    const { row } = block;
    if (row.type !== "paragraph") {
      this.set(block.id, "paragraph", {});
      return;
    }
    const into = this.#previous(block.id);
    if (into === undefined) return;
    const at = into.text.length;
    void this.#intent(async () => {
      await client.mutation(api.blocks.merge, { id: block.id, into: into.id });
      this.focus(into.id, at);
    });
  }

  indent(id: BlockId): void {
    void this.#intent(() => client.mutation(api.blocks.indent, { id }));
  }

  outdent(id: BlockId): void {
    void this.#intent(() => client.mutation(api.blocks.outdent, { id }));
  }

  /** Whether `key` covers every character of the selection in the block's shown text. */
  marked(block: Block, key: string): boolean {
    const { start, end } = block.selection;
    if (start >= end) return false;
    const { text, marks } = block.rich;
    const covered = new Uint8Array(end - start);
    for (const mark of marks) {
      if (mark.key !== key || mark.value === null || mark.value === false) continue;
      const from = Math.max(utf16(text, mark.from), start);
      const to = Math.min(utf16(text, mark.to), end);
      for (let at = from; at < to; at++) covered[at - start] = 1;
    }
    return covered.every((value) => value === 1);
  }

  /** Sets `key` to `value` over the selection, or clears it there when it is set throughout. */
  mark(key: string, value: Value, block = this.focusedBlock()): void {
    if (block === undefined) return;
    const { start, end } = block.selection;
    if (start >= end) return;
    const clear = value === true && this.marked(block, key);
    const base = block.text;
    void this.#intent(() =>
      client.mutation(api.blocks.mark, {
        id: block.id,
        from: start,
        to: end,
        key,
        value: clear ? null : value,
        base,
      }),
    );
  }

  /** A tap below the last block: its empty paragraph takes the cursor, else a new one does. */
  append(): void {
    const last = this.#order?.at(-1);
    const tail = last === undefined ? undefined : this.#blocks.get(last);
    if (tail !== undefined && tail.row.type === "paragraph" && tail.text === "") {
      this.focus(tail.id, 0);
      return;
    }
    void this.#intent(async () => {
      const created = this.#follow(
        await client.mutation(api.blocks.insert, {
          documentId: this.documentId,
          parent: null,
          after: last ?? null,
          type: "paragraph",
          props: paragraph,
          text: "",
        }),
      );
      this.focus(created, 0);
    });
  }

  /** A finger came down on the handle of `id`: the list holds still while it does. */
  lift(id: BlockId): void {
    this.drag.write({ id, moved: false, after: undefined });
  }

  /**
   * The dragged block's handle is `dy` from where the drag began: the entry it would land after
   * is the one whose middle it passed, counted through the rows' laid-out heights.
   */
  over(dy: number): void {
    const drag = this.drag.get();
    if (drag === null) return;
    const entries = this.entries.get();
    const from = this.#index.get(drag.id);
    if (from === undefined) return;
    let after: BlockId | null | undefined;
    let passed = 0;
    if (dy > 0) {
      for (let at = from + 1; at < entries.length; at++) {
        const entry = entries[at];
        if (entry === undefined) break;
        const height = this.heights.get(entry.key) ?? 0;
        if (passed + height / 2 > dy) break;
        passed += height;
        if (entry.kind === "block" && !this.#within(entry.id, drag.id)) after = entry.id;
      }
    } else {
      let above: BlockId | null = null;
      for (let at = from - 1; at >= 0; at--) {
        const entry = entries[at];
        if (entry === undefined) break;
        const height = this.heights.get(entry.key) ?? 0;
        if (passed + height / 2 > -dy) break;
        passed += height;
        above = null;
        for (let back = at - 1; back >= 0; back--) {
          const candidate = entries[back];
          if (candidate?.kind !== "block") continue;
          above = candidate.id;
          break;
        }
        after = above;
      }
    }
    if (after !== drag.after || !drag.moved) this.drag.write({ ...drag, moved: true, after });
  }

  /**
   * The drag ended: the block, with every block under it, lands in the gap after the entry it
   * passed: the first child of that entry when its children follow it, else after it beside it, or
   * first with nothing above; as the Swift, Kotlin and web editors place a drop. A drop inside its
   * own children moves nothing.
   */
  drop(): void {
    const drag = this.drag.get();
    this.drag.write(null);
    if (drag === null || !drag.moved || drag.after === undefined || drag.after === drag.id) return;
    const rest = this.entries
      .get()
      .filter(
        (entry): entry is Extract<Entry, { kind: "block" }> =>
          entry.kind === "block" && !this.#within(entry.id, drag.id),
      );
    const gap = drag.after === null ? 0 : rest.findIndex((entry) => entry.id === drag.after) + 1;
    if (gap < 0) return;
    const above = rest[gap - 1];
    const first = above !== undefined && rest[gap]?.parent === above.id;
    const parent = first ? above.id : (above?.parent ?? null);
    if (parent !== null && this.#within(parent, drag.id)) return;
    const after = first ? null : (above?.id ?? null);
    void this.#intent(() => client.mutation(api.blocks.move, { id: drag.id, parent, after }));
  }

  /** Whether `id` is `ancestor` or under it. */
  #within(id: BlockId, ancestor: BlockId): boolean {
    for (let at: BlockId | null = id; at !== null; at = this.#entry(at)?.parent ?? null)
      if (at === ancestor) return true;
    return false;
  }

  select(id: BlockId): void {
    const next = new Set(this.selected.get());
    if (!next.delete(id)) next.add(id);
    this.selected.write(next);
  }

  unselect(): void {
    this.selected.write(new Set());
  }

  /** The selected blocks in the list's order, each without those under a selected block. */
  #chosen(): BlockId[] {
    const selected = this.selected.get();
    const ids: BlockId[] = [];
    for (const entry of this.entries.get()) {
      if (entry.kind !== "block" || !selected.has(entry.id)) continue;
      let under = false;
      for (let parent = entry.parent; parent !== null; parent = this.#entry(parent)?.parent ?? null)
        if (selected.has(parent)) under = true;
      if (!under) ids.push(entry.id);
    }
    return ids;
  }

  copy(): void {
    this.#copied = this.#chosen().flatMap((id) => {
      const row = this.#blocks.get(id)?.row;
      return row === undefined ? [] : [row];
    });
    device.copy(this.#copied.map((row) => row.content.text).join("\n"));
  }

  remove(): void {
    const ids = this.#chosen();
    this.unselect();
    if (ids.length > 0) void this.#intent(() => client.mutation(api.blocks.remove, { ids }));
  }

  /** Picks an image and stores it after the block with the cursor (the end of the body when none has it). */
  async pick(): Promise<void> {
    const picked = await device.pick();
    if (picked === null) return;
    const focused = this.focused.get();
    const entry = focused === null ? undefined : this.#entry(focused);
    const after = entry?.id ?? this.#order?.at(-1) ?? null;
    const parent = entry?.parent ?? null;
    const upload = new Upload(this, picked, after, parent);
    this.previews.set(picked.token, picked.uri);
    this.#uploads.push(upload);
    this.#walk();
    void upload.store();
  }

  /** The upload's block was placed: its row shows it from here. */
  stored(upload: Upload, id: string): void {
    for (const block of this.#blocks.values()) if (block.id === id) this.#follow(block.id);
    this.#uploads = this.#uploads.filter((candidate) => candidate !== upload);
    this.#walk();
  }
}
