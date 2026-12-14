import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import type { FunctionReturnType, PaginationOptions, PaginationResult } from "convex/server";
import { ConvexError } from "convex/values";
import type { ComponentRef } from "react";
import type { TextInput } from "react-native";

import { client, upload, failures } from "./client";
import { device, type Picked } from "./device";
import { Blocks, decodeUploaded } from "../../lib/blocks";
import { type Failure } from "../../lib/failure";
import { Lead } from "./lead";

/** Where a page's writes stand: all answered, `running` still owed, or one refused. */
type Save =
  | { readonly kind: "saved" }
  | { readonly kind: "queued"; readonly running: number }
  | { readonly kind: "failed"; readonly failure: Failure; readonly running: number };

const saved: Save = { kind: "saved" };

import {
  continued,
  lists,
  numbered,
  paragraph,
  shortcuts,
  slashed,
  solid,
  turned,
  type Kind,
  type Props,
} from "../../lib/kinds";
import { chosen, dropped, Outline } from "../../lib/outline";
import { Pages } from "../../lib/pages";
import {
  clipped,
  covered,
  mapped,
  scalarAt,
  typed,
  type MarkValue,
  type Rich,
} from "../../lib/rich";
import { Signal } from "../../lib/signal";
import { Title } from "../../lib/title";
import { body, unsealed } from "../../lib/workspace";

type Read = FunctionReturnType<typeof api.pages.blocks>["page"][number];
/** A block row as the editor reads it, its text and props opened (`body`). */
export type Row = Omit<Read, "content" | "props"> & { content: Rich; props: Props };
type OrderRow = FunctionReturnType<typeof api.pages.outline>[number];
export type BlockId = Id<"blocks">;
type Input = ComponentRef<typeof TextInput>;
type Caret = { start: number; end: number };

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

export type View = { readonly row: Row; readonly rich: Rich; readonly epoch: number };

export type Menu =
  | { mode: "slash"; id: BlockId; start: number; query: string }
  | { mode: "turn"; ids: readonly BlockId[] };

export type Drag = { id: BlockId; moved: boolean; after: BlockId | null | undefined };

type Frame = {
  readonly ids: readonly BlockId[];
  at: number;
  readonly parent: BlockId | null;
  readonly depth: number;
  number: number;
};

type Laid = {
  readonly frames: Frame[];
  readonly seen: Set<BlockId>;
  readonly skipped: Set<BlockId>;
  walked: Entry[];
};

const PAGE = 64;

/** A block as the editor reads it: its text and props, or locked where this device cannot open them. */
function opened(row: Read): Row {
  return { ...row, ...body(row) };
}

/**
 * A page of blocks as `Pages` reads it, each block opened: an answer whose page is the one read
 * before keeps its opened rows, so an unchanged page stays the same array.
 */
class Opener {
  #cached:
    | {
        readonly read: PaginationResult<Read>;
        readonly opened: PaginationResult<Row>;
      }
    | undefined;

  constructor(
    private readonly watch: {
      onUpdate(callback: () => void): () => void;
      localQueryResult(): PaginationResult<Read> | undefined;
    },
  ) {}

  onUpdate(callback: () => void): () => void {
    return this.watch.onUpdate(callback);
  }

  localQueryResult(): PaginationResult<Row> | undefined {
    const read = this.watch.localQueryResult();
    if (read === undefined) {
      this.#cached = undefined;
      return undefined;
    }
    if (this.#cached?.read === read) return this.#cached.opened;
    const openedPage = { ...read, page: read.page.map(opened) };
    this.#cached = { read, opened: openedPage };
    return openedPage;
  }
}

/** The storage id an upload URL's answer names, as Convex's upload answers `{ storageId }`. */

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

function sameStanding(left: Row, right: Row): boolean {
  return left.type === right.type && left.props.start === right.props.start;
}

/** A refused write as the editor says it: a block deleted first is the block's, not the page's. */
function refusal(error: unknown): Failure {
  const failure = failures.decode(error);
  return failure.code === "NOT_FOUND"
    ? { kind: "said", code: failure.code, message: "Someone deleted that block first." }
    : failure;
}

export class Block {
  row: Row;
  input: Input | null = null;
  selection: Caret = { start: 0, end: 0 };
  placing: Caret | undefined;
  readonly writer: Title;
  readonly view: Signal<View>;

  /** @param space The space the block's page is in, which a keystroke's text is sealed to. */
  /** @param blocks The page's writes, which seal a keystroke's text to its space. */
  constructor(row: Row, blocks: Blocks) {
    this.row = row;
    this.view = new Signal<View>({ row, rich: row.content, epoch: 0 });
    this.writer = new Title(
      ({ base, next }) => blocks.type(this.key, base, next),
      row.content.text,
    );
  }

  get id(): BlockId {
    return this.row._id;
  }

  /** The key the block is made under, the same from its optimistic row to the row its run lands. */
  get key(): string {
    return this.row.key;
  }

  get text(): string {
    return this.view.get().rich.text;
  }

  get rich(): Rich {
    return this.view.get().rich;
  }

  type(next: string): Promise<void> {
    const view = this.view.get();
    this.view.write({ ...view, rich: typed(view.rich, view.rich.text, next) });
    return this.writer.type(next).then(() => {
      if (!this.writer.pending) this.read(this.row, true);
    });
  }

  read(row: Row, again = false): void {
    if (row === this.row && !again) return;
    this.row = row;
    this.writer.read(row.content.text);
    const view = this.view.get();
    const rich = this.writer.pending || this.writer.failed ? view.rich : row.content;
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

  reset(): void {
    const view = this.view.get();
    this.view.write({ ...view, epoch: view.epoch + 1 });
  }

  place(start: number, end = start): void {
    this.selection = { start, end };
    this.placing = undefined;
    this.input?.setSelection(start, end);
  }
}

export class Upload {
  readonly state = new Signal<{ phase: "unstored" } | { phase: "failed"; failure: Failure }>({
    phase: "unstored",
  });

  constructor(
    private readonly body: Body,
    readonly picked: Picked,
    public after: BlockId | null,
    public parent: BlockId | null,
  ) {}

  async store(): Promise<void> {
    this.state.write({ phase: "unstored" });
    const { picked } = this;
    try {
      const bytes = device.bytes(picked.path);
      const answer = await upload(await this.body.blocks.uploadUrl(), {
        method: "POST",
        headers: { "Content-Type": picked.contentType },
        body: bytes,
      });
      const storage = answer.ok ? decodeUploaded(await answer.json()) : undefined;
      if (storage === undefined) {
        throw new ConvexError({ code: "NOT_UPLOADED", name: picked.name });
      }
      await this.body.blocks.image(
        { parent: this.body.named(this.parent), after: this.body.named(this.after) },
        picked.token,
        {
          storage,
          token: picked.token,
          name: picked.name,
          contentType: picked.contentType,
          width: picked.width,
          height: picked.height,
        },
      );
    } catch (error) {
      this.state.write({ phase: "failed", failure: refusal(error) });
      return;
    }
    this.body.stored(this);
  }
}

export class Body {
  readonly entries = new Signal<readonly Entry[]>([]);
  readonly loaded = new Signal(false);
  readonly whole = new Signal(false);
  readonly focused = new Signal<BlockId | null>(null);
  readonly range = new Signal<string | null>(null);
  readonly menu = new Signal<Menu | null>(null);
  readonly selected = new Signal<ReadonlySet<BlockId>>(new Set());
  readonly drag = new Signal<Drag | null>(null);
  readonly folded = new Signal<ReadonlySet<BlockId>>(new Set());
  readonly viewing = new Signal<{ uri: string; aspect: number } | null>(null);
  readonly save = new Signal<Save>(saved);
  readonly refused = new Signal<unknown>(undefined);
  /** The page's first top-level block while it is a paragraph: the second line of the {@link Lead}. */
  readonly head = new Signal<Block | undefined>(undefined);
  readonly lead: Lead;
  readonly previews = new Map<string, string>();
  readonly heights = new Map<string, number>();
  reveal: ((key: string) => void) | undefined;

  #blocks = new Map<BlockId, Block>();
  /** Every block by its key, so a block keeps its input while its row's id lands. */
  readonly #keyed = new Map<string, Block>();
  #outline: Outline | undefined;
  #read: readonly (readonly Row[])[] | undefined;
  #laid: Laid | undefined;
  #index = new Map<string, number>();
  #uploads: Upload[] = [];
  /** Where the caret goes once the input of the block keyed `key` is in the list. */
  #focusing: { key: string; caret: Caret } | undefined;
  #copied: Row[] = [];
  readonly #outlineWatch: {
    onUpdate(callback: () => void): () => void;
    localQueryResult(): readonly OrderRow[] | undefined;
  };
  readonly #pages: Pages<Row>;
  readonly #stops: (() => void)[] = [];
  /** The page's writes, each one replicated mutation. */
  readonly blocks: Blocks;

  private constructor(
    readonly space: Id<"spaces">,
    readonly page: Id<"pages">,
  ) {
    this.blocks = new Blocks(client, space, page);
    this.lead = new Lead(this);
    this.#outlineWatch = client.watchQuery(api.pages.outline, { id: page });
    this.#pages = new Pages(
      (paginationOpts: PaginationOptions) =>
        new Opener(client.watchQuery(api.pages.blocks, { id: page, paginationOpts })),
      PAGE,
    );
  }

  static open(space: Id<"spaces">, page: Id<"pages">): Body {
    const body = new Body(space, page);
    const row = client.watchQuery(api.pages.get, { id: page });
    const readTitle = (): void => {
      try {
        const read = row.localQueryResult();
        const title = read ? unsealed<string>(read.page.title) : undefined;
        if (title !== undefined) body.lead.read(title);
      } catch {
        return;
      }
    };
    const sync = (): void => body.#sync();
    body.#stops.push(
      row.onUpdate(readTitle),
      body.#outlineWatch.onUpdate(sync),
      body.#pages.subscribe(sync),
    );
    body.#sync();
    readTitle();
    return body;
  }

  close(): void {
    for (const stop of this.#stops.splice(0)) stop();
    this.lead.close();
    this.#pages.close();
  }

  /** The block made under `key`, from its optimistic row on. */
  keyed(key: string): Block | undefined {
    return this.#keyed.get(key);
  }

  block(id: BlockId): Block | undefined {
    return this.#blocks.get(id);
  }

  #sync(): void {
    while (this.#pages.snapshot.status === "CanLoadMore" && this.#pages.loadMore()) {}
    let rows: readonly OrderRow[] | undefined;
    try {
      rows = this.#outlineWatch.localQueryResult();
    } catch (error) {
      this.refused.write(error);
      return;
    }
    const outlineMoved = rows !== this.#outline?.rows;
    if (outlineMoved) this.#outline = rows === undefined ? undefined : new Outline(rows);
    const snapshot = this.#pages.snapshot;
    if (snapshot.status === "Failed") return this.refused.write(snapshot.error);
    if (this.refused.get() !== undefined) this.refused.write(undefined);
    const { pages, status } = snapshot;
    if (rows === undefined || status === "LoadingFirstPage") return this.#unload();
    this.whole.write(status === "Exhausted");
    const before = this.#read;
    const pagesMoved =
      before === undefined ||
      before.length !== pages.length ||
      pages.some((page, at) => page !== before[at]);
    if (!outlineMoved && !pagesMoved) return;
    this.#read = pages;
    if (
      outlineMoved ||
      before === undefined ||
      this.#outline === undefined ||
      pages.length < before.length
    )
      return this.#whole();
    let placed = false;
    for (const [at, was] of before.entries()) {
      const page = pages[at];
      if (page === was) continue;
      if (page === undefined || page.length !== was.length) return this.#whole();
      for (const [index, row] of page.entries())
        if (row._id !== was[index]?._id) return this.#whole();
      for (const row of page) {
        const block = this.#blocks.get(row._id);
        if (block === undefined) return this.#whole();
        if (block.row === row) continue;
        if (!sameStanding(block.row, row)) placed = true;
        block.read(row);
      }
    }
    const laid = this.#laid;
    if (this.#grow(pages, before.length) || placed || laid === undefined) this.#walk();
    else this.#resume(laid);
  }

  #unload(): void {
    this.#read = undefined;
    this.#laid = undefined;
    this.#blocks = new Map();
    this.#keyed.clear();
    this.#index = new Map();
    if (this.entries.get().length > 0) this.entries.write([]);
    if (this.head.get() !== undefined) this.head.write(undefined);
    if (this.focused.get() !== null) this.focused.write(null);
    if (this.selected.get().size > 0) this.selected.write(new Set());
    if (this.whole.get()) this.whole.write(false);
    if (this.loaded.get()) this.loaded.write(false);
  }

  #grow(pages: readonly (readonly Row[])[], from: number): boolean {
    let landed = false;
    for (let at = from; at < pages.length; at++)
      for (const row of pages[at] ?? []) {
        if (this.#blocks.get(row._id) === undefined)
          landed ||= this.#laid?.skipped.has(row._id) === true;
        this.#blocks.set(row._id, this.#made(row));
      }
    return landed;
  }

  #whole(): void {
    const pages = this.#read;
    if (this.#outline === undefined || pages === undefined) return;
    const next = new Map<BlockId, Block>();
    for (const page of pages) for (const row of page) next.set(row._id, this.#made(row));
    const keys = new Set([...next.values()].map((block) => block.key));
    for (const [key, block] of this.#keyed) {
      if (keys.has(key)) continue;
      this.#keyed.delete(key);
      if (this.focused.get() === block.id) this.focused.write(null);
    }
    this.#blocks = next;
    const held = new Set(next.keys());
    this.#walk();
    const selected = this.selected.get();
    if ([...selected].some((id) => !held.has(id)))
      this.selected.write(new Set([...selected].filter((id) => held.has(id))));
    this.loaded.write(true);
  }

  /** The block keyed as `row` is, made the first time a row of it is read, reading `row`. */
  #made(row: Row): Block {
    const block = this.#keyed.get(row.key);
    if (block !== undefined) {
      block.read(row);
      return block;
    }
    const made = new Block(row, this.blocks);
    this.#keyed.set(row.key, made);
    return made;
  }

  /** The key a write names the block shown under `id` by; the body's place for none. */
  named(id: BlockId | null): string | null {
    return id === null ? null : (this.#blocks.get(id)?.key ?? null);
  }

  #walk(): void {
    const order = this.#outline?.order;
    if (order === undefined) return;
    const was = this.entries.get();
    let last: string | undefined;
    for (let at = was.length - 1; at >= 0 && last === undefined; at--) {
      const entry = was[at];
      if (entry?.kind === "block" && this.#blocks.has(entry.id)) last = entry.id;
    }
    const previous = new Map(was.map((entry) => [entry.key, entry]));
    const laid: Laid = {
      frames: [{ ids: order, at: 0, parent: null, depth: 0, number: 0 }],
      seen: new Set(),
      skipped: new Set(),
      walked: [],
    };
    this.#pending(laid, null, 0, previous);
    const cut = this.#lay(laid, last, previous);
    if (cut !== undefined) laid.walked.length = cut;
    const next = laid.walked;
    this.#laid = cut === undefined ? laid : undefined;
    this.#headed();
    if (next.length === was.length && next.every((entry, at) => entry === was[at])) return;
    this.#index = new Map(next.map((entry, at) => [entry.id, at]));
    this.entries.write(next);
  }

  #headed(): void {
    const first = this.#outline?.order[0];
    const block = first === undefined ? undefined : this.#blocks.get(first);
    // An order whose first block has not loaded is not a page without a head: dropping the line
    // under the title would collapse the caret on it.
    if (first !== undefined && block === undefined) return;
    this.head.write(block?.row.type === "paragraph" ? block : undefined);
    const focusing = this.#focusing;
    const aimed = focusing === undefined ? undefined : this.#keyed.get(focusing.key);
    if (focusing === undefined || aimed === undefined || !this.lead.holds(aimed.id)) return;
    this.#focusing = undefined;
    this.lead.focus(focusing.caret.start, focusing.caret.end);
  }

  #resume(laid: Laid): void {
    const was = laid.walked;
    laid.walked = was.slice();
    this.#lay(laid, undefined);
    this.#headed();
    if (laid.walked.length === was.length) {
      laid.walked = was;
      return;
    }
    for (let at = was.length; at < laid.walked.length; at++) {
      const entry = laid.walked[at];
      if (entry !== undefined) this.#index.set(entry.id, at);
    }
    this.entries.write(laid.walked);
  }

  /** Stops at a block no page holds once `last` is passed (`docs/spec/principles.yaml, Deterministic`), its frames left there to resume. */
  #lay(
    laid: Laid,
    last: string | undefined,
    previous?: ReadonlyMap<string, Entry>,
  ): number | undefined {
    const whole = this.whole.get();
    const folded = this.folded.get();
    const { frames, seen } = laid;
    let passed = last === undefined;
    let missing: number | undefined;
    for (let frame = frames.at(-1); frame !== undefined; frame = frames.at(-1)) {
      const id = frame.ids[frame.at];
      if (id === undefined) {
        frames.pop();
        continue;
      }
      const block = this.#blocks.get(id);
      if (block === undefined) {
        if (!whole) missing ??= laid.walked.length;
        if (!whole && passed) return undefined;
        laid.skipped.add(id);
      }
      frame.at++;
      if (block === undefined || seen.has(id)) continue;
      seen.add(id);
      const { row } = block;
      if (id === last) passed = true;
      frame.number = numbered(frame.number, row.type, row.props.start);
      const { parent, depth, number } = frame;
      const kept = previous?.get(id);
      laid.walked.push(
        kept?.kind === "block" &&
          kept.id === id &&
          kept.parent === parent &&
          kept.depth === depth &&
          kept.number === number
          ? kept
          : { kind: "block", id, key: block.key, parent, depth, number },
      );
      this.#pending(laid, id, depth, previous);
      const children = this.#outline?.children(id) ?? [];
      if (row.type !== "toggleListItem" || !folded.has(id))
        frames.push({ ids: children, at: 0, parent: id, depth: depth + 1, number: 0 });
    }
    return passed ? undefined : missing;
  }

  #pending(
    laid: Laid,
    after: BlockId | null,
    depth: number,
    previous: ReadonlyMap<string, Entry> | undefined,
  ): void {
    for (const upload of this.#uploads) {
      if (upload.after !== after) continue;
      const key = upload.picked.token;
      const kept = previous?.get(key);
      laid.walked.push(
        kept?.kind === "upload" && kept.depth === depth
          ? kept
          : { kind: "upload", id: key, key, depth, upload },
      );
    }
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

  attach(block: Block, input: Input | null): void {
    block.input = input;
    const focusing = this.#focusing;
    if (input === null || focusing?.key !== block.key) return;
    this.#focusing = undefined;
    input.focus();
    block.place(focusing.caret.start, focusing.caret.end);
  }

  focus(id: BlockId, start: number, end = start): void {
    const block = this.#blocks.get(id);
    if (block !== undefined) this.#aim(block.key, start, end);
  }

  /** Puts the caret at `start` to `end` of the block keyed `key` now, or once its input is in the list. */
  #aim(key: string, start: number, end = start): void {
    const block = this.#keyed.get(key);
    if (block !== undefined && this.lead.holds(block.id)) {
      this.#focusing = undefined;
      this.lead.focus(start, end);
      return;
    }
    if (block?.input) {
      this.#focusing = undefined;
      block.input.focus();
      block.place(start, end);
      return;
    }
    this.#focusing = { key, caret: { start, end } };
    if (block !== undefined && this.#index.has(block.id)) this.reveal?.(block.id);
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

  #track<T>(write: Promise<T>): Promise<T | undefined> {
    const before = this.save.get();
    this.save.write(
      before.kind === "saved"
        ? { kind: "queued", running: 1 }
        : { ...before, running: before.running + 1 },
    );
    return write.then(
      (value) => {
        this.#answered(undefined);
        return value;
      },
      (error: unknown) => {
        this.#answered(refusal(error));
        return undefined;
      },
    );
  }

  #answered(refused: Failure | undefined): void {
    const now = this.save.get();
    const running = now.kind === "saved" ? 0 : now.running - 1;
    if (refused !== undefined) this.save.write({ kind: "failed", failure: refused, running });
    else if (now.kind === "failed") this.save.write({ ...now, running });
    else this.save.write(running === 0 ? saved : { kind: "queued", running });
  }

  /**
   * Runs `run` now: it calls its writes as it is made, as a keystroke does, and the client runs a
   * device's writes in the order they were called and lays each one's optimistic update at its call
   * (docs/spec/mutations/optimistic.yaml, Plain), so the next key lands in the rows it left.
   */
  #intent<T>(run: () => Promise<T>): Promise<T | undefined> {
    return this.#track(run());
  }

  retry(): void {
    const now = this.save.get();
    const running = now.kind === "saved" ? 0 : now.running;
    this.save.write(running === 0 ? saved : { kind: "queued", running });
    for (const block of this.#blocks.values())
      if (block.writer.failed) void this.#track(block.type(block.text));
  }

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
      block.reset();
      this.indent(block.id);
      return;
    }
    void this.#track(block.type(next));
    if (!this.#shortcut(block, next, cursor)) this.#slashed(block, next, cursor);
  }

  #paste(block: Block, base: string, next: string): void {
    const copied = this.#copied.map((row) => row.content.text).join("\n");
    const at = cursorAfter(base, next);
    let prefix = 0;
    while (prefix < base.length && base[prefix] === next[prefix]) prefix++;
    const inserted = next.slice(prefix, at);
    if (this.#copied.length > 0 && inserted === copied) {
      block.reset();
      void this.#insertRows(block, this.#copied);
      return;
    }
    const [first = "", ...rest] = next.split("\n");
    void this.#track(block.type(first));
    void this.#insertRows(
      block,
      rest.map((text) => ({ type: "paragraph", props: paragraph, content: { text, marks: [] } })),
    );
  }

  #insertRows(
    after: Block,
    rows: readonly { type: string; props: Props; content: Rich }[],
  ): Promise<unknown> {
    const parent = this.named(this.#entry(after.id)?.parent ?? null);
    return this.#intent(async () => {
      let previous = after.key;
      const written: Promise<unknown>[] = [];
      for (const row of rows) {
        const key = crypto.randomUUID();
        written.push(this.#insert(parent, previous, key, row));
        if (row.content.marks.length > 0) written.push(this.blocks.edit(key, row.content));
        previous = key;
      }
      this.#aim(previous, rows.at(-1)?.content.text.length ?? 0);
      await Promise.all(written);
    });
  }

  /**
   * A new block made under `key` after the block keyed `after` under the one keyed `parent`: its
   * marks are a later edit, since an insert seeds characters alone.
   */
  #insert(
    parent: string | null,
    after: string | null,
    key: string,
    row: { type: string; props: Props; content: Rich },
  ): Promise<BlockId> {
    return this.blocks.insert({ parent, after }, key, row.type, row.props, row.content.text);
  }

  #shortcut(block: Block, next: string, cursor: number): boolean {
    if (block.row.type !== "paragraph") return false;
    const prefix = next.slice(0, cursor);
    const kind = shortcuts.get(prefix);
    if (kind === undefined) return false;
    this.menu.write(null);
    this.#convert(block, kind.type, kind.props, prefix);
    return true;
  }

  #slashed(block: Block, next: string, cursor: number): void {
    const open = slashed(next, cursor);
    const menu = this.menu.get();
    if (open === undefined) {
      if (menu?.mode === "slash") this.menu.write(null);
      return;
    }
    const { start, query } = open;
    if (
      menu?.mode === "slash" &&
      menu.id === block.id &&
      menu.start === start &&
      menu.query === query
    )
      return;
    this.menu.write({ mode: "slash", id: block.id, start, query });
  }

  turn(): void {
    const selected = this.#chosen();
    const focused = this.focused.get();
    const ids = selected.length > 0 ? selected : focused === null ? [] : [focused];
    if (ids.length > 0) this.menu.write({ mode: "turn", ids });
  }

  choose(kind: Kind): void {
    const menu = this.menu.get();
    this.menu.write(null);
    if (menu === null) return;
    if (menu.mode === "turn") {
      if (kind.type === "image") return void this.pick();
      void this.#intent(() =>
        Promise.all(menu.ids.map((id) => this.#setNow(id, kind.type, kind.props))),
      );
      return;
    }
    const block = this.#blocks.get(menu.id);
    if (block === undefined) return;
    const text = block.text;
    const end = Math.min(block.selection.end, text.length);
    const strip = menu.start < end ? text.slice(menu.start, end) : "";
    // A command typed mid-line takes the space that set it off with it.
    const from = menu.start > 0 && text[menu.start - 1] === " " ? menu.start - 1 : menu.start;
    if (kind.type === "image" || kind.type === "divider") {
      if (strip !== "") void this.#track(block.type(text.slice(0, from) + text.slice(end)));
      if (kind.type === "image") return void this.pick();
      void this.#intent(async () => {
        const made = this.#insert(
          this.named(this.#entry(block.id)?.parent ?? null),
          block.key,
          crypto.randomUUID(),
          { type: "divider", props: {}, content: { text: "", marks: [] } },
        );
        this.#aim(block.key, from);
        await made;
      });
      return;
    }
    if (menu.start === 0) {
      this.#convert(block, kind.type, kind.props, strip);
      return;
    }
    if (strip !== "") void this.#track(block.type(text.slice(0, from) + text.slice(end)));
    if (!this.lead.holds(block.id) || kind.type === "paragraph")
      return this.set(block.id, kind.type, kind.props);
    // A kind other than a paragraph takes the line under the title into the body: the caret follows.
    void this.#intent(async () => {
      const set = this.#setNow(block.id, kind.type, kind.props);
      this.#aim(block.key, from);
      await set;
    });
  }

  #props(id: BlockId, type: string, props: Props): Props {
    return turned(this.#blocks.get(id)?.row.props ?? {}, type, props);
  }

  #convert(block: Block, type: string, props: Props, strip: string): void {
    const full = this.#props(block.id, type, props);
    void this.#intent(() => this.blocks.convert(block.key, type, full, strip));
  }

  #setNow(id: BlockId, type: string, props: Props): Promise<null> {
    return this.#write(id, type, this.#props(id, type, props));
  }

  #write(id: BlockId, type: string, props: Props): Promise<null> {
    const key = this.named(id);
    return key === null ? Promise.resolve(null) : this.blocks.set(key, type, props);
  }

  set(id: BlockId, type: string, props: Props): void {
    void this.#intent(() => this.#setNow(id, type, props));
  }

  check(id: BlockId): void {
    const row = this.#blocks.get(id)?.row;
    if (row === undefined) return;
    void this.#intent(() =>
      this.#write(id, row.type, { ...row.props, checked: row.props.checked !== true }),
    );
  }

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
    const key = crypto.randomUUID();
    void this.#intent(async () => {
      const made = this.blocks.split(block.key, at, key, continued(row.type, row.props), text);
      this.#aim(key, 0);
      const marked = rest.length === 0 ? null : this.blocks.edit(key, { text: tail, marks: rest });
      await made;
      await marked;
    });
  }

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
      const merged = this.blocks.merge(block.key, into.key);
      this.#aim(into.key, at);
      await merged;
    });
  }

  indent(id: BlockId): void {
    const key = this.named(id);
    if (key !== null) void this.#intent(() => this.blocks.indent(key));
  }

  outdent(id: BlockId): void {
    const key = this.named(id);
    if (key !== null) void this.#intent(() => this.blocks.outdent(key));
  }

  marked(block: Block, key: string): boolean {
    const { start, end } = block.selection;
    return covered(block.rich, key, start, end);
  }

  mark(key: string, value: MarkValue, block = this.focusedBlock()): void {
    if (block === undefined) return;
    const { start, end } = block.selection;
    if (start >= end) return;
    const clear = value === true && this.marked(block, key);
    void this.#intent(() =>
      this.blocks.mark(block.key, block.text, start, end, key, clear ? null : value),
    );
  }

  /**
   * A keystroke in the {@link Lead}'s head line, the caret then at `cursor` in it, written as
   * typed: a slash command opens the menu as in any block; no shortcut opens there.
   */
  key(block: Block, next: string, cursor: number): void {
    block.selection = { start: cursor, end: cursor };
    void this.#track(block.type(next));
    this.#slashed(block, next, cursor);
  }

  /**
   * New top-level paragraphs of `first` and then `rest` after the block keyed `after` (first when
   * null), each shown as its insert is called, the caret at the start of the last when `aim`: the
   * first's key.
   */
  place(after: string | null, first: string, rest: readonly string[], aim: boolean): string {
    const head = crypto.randomUUID();
    let previous = after;
    const written: Promise<BlockId>[] = [];
    for (const [index, text] of [first, ...rest].entries()) {
      const key = index === 0 ? head : crypto.randomUUID();
      written.push(
        this.#insert(null, previous, key, {
          type: "paragraph",
          props: paragraph,
          content: { text, marks: [] },
        }),
      );
      previous = key;
    }
    if (aim && previous !== null) this.#aim(previous, 0);
    void this.#track(Promise.all(written));
    return head;
  }

  /** Deletes the block keyed `key`, which this device inserted and nothing else holds yet. */
  discard(key: string): void {
    void this.#track(this.blocks.remove([key]));
  }

  /**
   * The head joined to the title ({@link Lead}): its children move to the top level after it, last
   * first so they keep their order, and it is deleted. Answers `true` once both are written.
   */
  join(block: Block): Promise<true | undefined> {
    const children = [...(this.#outline?.children(block.id) ?? [])]
      .reverse()
      .flatMap((id) => this.named(id) ?? []);
    return this.#intent(async () => {
      await Promise.all([
        ...children.map((key) => this.blocks.outdent(key)),
        this.blocks.remove([block.key]),
      ]);
      return true as const;
    });
  }

  append(): void {
    const last = this.#outline?.order.at(-1);
    const tail = last === undefined ? undefined : this.#blocks.get(last);
    if (tail !== undefined && tail.row.type === "paragraph" && tail.text === "") {
      this.focus(tail.id, 0);
      return;
    }
    const key = crypto.randomUUID();
    void this.#intent(async () => {
      const made = this.#insert(null, this.named(last ?? null), key, {
        type: "paragraph",
        props: paragraph,
        content: { text: "", marks: [] },
      });
      this.#aim(key, 0);
      await made;
    });
  }

  lift(id: BlockId): void {
    this.drag.write({ id, moved: false, after: undefined });
  }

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
    const { parent, after } = dropped(rest, gap);
    if (parent !== null && this.#within(parent, drag.id)) return;
    const key = this.named(drag.id);
    if (key === null) return;
    void this.#intent(() => this.blocks.move(key, this.named(parent), this.named(after)));
  }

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

  #chosen(): BlockId[] {
    const blocks = this.entries
      .get()
      .filter((entry): entry is Extract<Entry, { kind: "block" }> => entry.kind === "block");
    return chosen(blocks, this.selected.get());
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
    const keys = ids.flatMap((id) => this.named(id) ?? []);
    if (keys.length > 0) void this.#intent(() => this.blocks.remove(keys));
  }

  async pick(): Promise<void> {
    const picked = await device.pick();
    if (picked === null) return;
    const focused = this.focused.get();
    const entry = focused === null ? undefined : this.#entry(focused);
    const after = entry?.id ?? this.#outline?.order.at(-1) ?? null;
    const parent = entry?.parent ?? null;
    const upload = new Upload(this, picked, after, parent);
    this.previews.set(picked.token, picked.uri);
    this.#uploads.push(upload);
    this.#walk();
    void upload.store();
  }

  stored(upload: Upload): void {
    this.#uploads = this.#uploads.filter((candidate) => candidate !== upload);
    this.#walk();
  }
}
