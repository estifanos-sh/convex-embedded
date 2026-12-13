import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { image as storeImage } from "$local/attachments";
import { cut, joined, stripped } from "$convex/lib/blocks";
import type { FunctionReturnType, PaginationOptions, PaginationResult } from "convex/server";
import { ConvexError, type Value } from "convex/values";
import type { ComponentRef } from "react";
import type { TextInput } from "react-native";

import { client, upload } from "./client";
import { device, type Picked } from "./device";
import { decodeFailure, type Failure } from "./failure";
import { Lead } from "./lead";

/** Where a page's writes stand: all answered, `running` still owed, or one refused. */
type Save =
  | { readonly kind: "saved" }
  | { readonly kind: "queued"; readonly running: number }
  | { readonly kind: "failed"; readonly failure: Failure; readonly running: number };

const saved: Save = { kind: "saved" };

import { lists, paragraph, shortcuts, solid, turned, type Kind, type Props } from "../../lib/kinds";
import { Pages } from "../../lib/pages";
import { clipped, mapped, marked, scalarAt, typed, utf16, type Rich } from "../../lib/rich";
import { Signal } from "../../lib/signal";
import { Title } from "../../lib/title";
import { body, readable } from "../../lib/workspace";
import { shown, Written, type Sealed } from "../../lib/written";

export type Row = FunctionReturnType<typeof api.pages.blocks>["page"][number];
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
  readonly hidden: Set<BlockId>;
  readonly skipped: Set<BlockId>;
  walked: Entry[];
};

const PAGE = 64;
const FILES = "/__convex_embedded/file/";

/**
 * A private block as the editor reads it: its opened `sealed` value in the place of the shared
 * `content` and `props`, which a private space keeps empty. A shared block is the row itself.
 */
function opened(row: Row): Row {
  return row.sealed === undefined ? row : { ...row, ...body(row) };
}

/**
 * A page of blocks as `Pages` reads it, each private block opened: an answer whose page is the one
 * read before keeps its opened rows, so an unchanged page stays the same array.
 */
class Opener {
  #read: PaginationResult<Row> | undefined;
  #opened: PaginationResult<Row> | undefined;

  constructor(
    private readonly watch: {
      onUpdate(callback: () => void): () => void;
      localQueryResult(): PaginationResult<Row> | undefined;
    },
  ) {}

  onUpdate(callback: () => void): () => void {
    return this.watch.onUpdate(callback);
  }

  localQueryResult(): PaginationResult<Row> | undefined {
    const read = this.watch.localQueryResult();
    if (read === undefined || read === this.#read) return this.#opened;
    this.#read = read;
    this.#opened = read.page.some((row) => row.sealed !== undefined)
      ? { ...read, page: read.page.map(opened) }
      : read;
    return this.#opened;
  }
}

export function fileToken(url: string): string | undefined {
  return url.startsWith(FILES) ? decodeURIComponent(url.slice(FILES.length)) : undefined;
}

/** The storage id an upload URL's answer names, as Convex's upload answers `{ storageId }`. */
export function decodeUploaded(input: unknown): Id<"_storage"> | undefined {
  if (typeof input !== "object" || input === null || !("storageId" in input)) return undefined;
  const { storageId } = input;
  return namedStorage(storageId) ? storageId : undefined;
}

function namedStorage(id: unknown): id is Id<"_storage"> {
  return typeof id === "string" && id !== "";
}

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
  const failure = decodeFailure(error);
  return failure.code === "NOT_FOUND"
    ? { kind: "said", code: failure.code, message: "Someone deleted that block first." }
    : failure;
}

/** A private space, whose blocks the editor writes whole ({@link Written}). */
export type Private = { readonly space: Id<"spaces">; readonly written: Written };

export class Block {
  row: Row;
  input: Input | null = null;
  selection: Caret = { start: 0, end: 0 };
  placing: Caret | undefined;
  readonly writer: Title;
  readonly view: Signal<View>;

  /**
   * @param sealed The private space the block's page is in, whose blocks the editor writes whole;
   * `null` in a shared space, whose text merges per character.
   */
  constructor(
    row: Row,
    private readonly sealed: Private | null,
  ) {
    this.row = row;
    this.view = new Signal<View>({ row, rich: row.content, epoch: 0 });
    this.writer = new Title(({ base, next }) => {
      const id = this.id;
      const sealed = this.sealed;
      if (sealed === null)
        return client.mutation(api.blocks.type, {
          id,
          text: next,
          ...(base === undefined ? {} : { base }),
        });
      const { type, value } = this.value(base ?? next);
      const content = typed(value.content, base, next);
      return written(sealed, this, { type, value: { ...value, content } });
    }, row.content.text);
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

  /** A private block's type and value, the latest this device wrote, its marks laid onto `text`. */
  value(text: string): Sealed {
    const { row } = this;
    const read = { type: row.type, value: { content: row.content, props: row.props } };
    const held = this.sealed === null ? read : this.sealed.written.value(this.id, read);
    return { type: held.type, value: { ...held.value, content: shown(held.value.content, text) } };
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

/** Writes `sealed` to the private `block` whole, held as its value until the write returns. */
function written(at: Private, block: Block, sealed: Sealed): Promise<null> {
  const { type, value } = sealed;
  return at.written.write(
    block.id,
    sealed,
    client.mutation(api.blocks.sealedWrite, { space: at.space, id: block.id, type, sealed: value }),
  );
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
      if (this.body.sealed) {
        const url = await client.mutation(api.files.generateUploadUrl, {});
        const answer = await upload(url, {
          method: "POST",
          headers: { "Content-Type": picked.contentType },
          body: bytes,
        });
        const storage = answer.ok ? decodeUploaded(await answer.json()) : undefined;
        if (storage === undefined) {
          throw new ConvexError({ code: "NOT_UPLOADED", name: picked.name });
        }
        await client.mutation(api.blocks.sealedImage, {
          space: this.body.space,
          page: this.body.page,
          parent: this.parent,
          after: this.after,
          token: picked.token,
          file: storage,
          type: "image",
          sealed: {
            content: { text: "", marks: [] },
            props: {
              backgroundColor: "default",
              caption: "",
              height: picked.height,
              name: picked.name,
              previewWidth: picked.width,
              showPreview: true,
              textAlignment: "left",
              url: `${FILES}${encodeURIComponent(picked.token)}`,
              width: picked.width,
            },
          },
        });
      } else {
        await client.action(storeImage, {
          bytes: bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength),
          contentType: picked.contentType,
          space: this.body.space,
          page: this.body.page,
          name: picked.name,
          token: picked.token,
          parent: this.parent,
          after: this.after,
          width: picked.width,
          height: picked.height,
        });
      }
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

  readonly #blocks = new Map<BlockId, Block>();
  readonly #disclosed = new Map<BlockId, () => void>();
  readonly #awaited = new Map<string, (id: BlockId) => void>();
  #order: readonly BlockId[] | undefined;
  /** The children each block with an order row lists, as the outline last answered. */
  #children = new Map<BlockId, readonly BlockId[]>();
  #outline: readonly OrderRow[] | undefined;
  #read: readonly (readonly Row[])[] | undefined;
  #laid: Laid | undefined;
  readonly #home = new Map<BlockId, number>();
  #index = new Map<string, number>();
  #uploads: Upload[] = [];
  #serial: Promise<unknown> = Promise.resolve();
  #focusing: { id: BlockId; caret: Caret } | undefined;
  #copied: Row[] = [];
  readonly #pages: Pages<Row>;
  readonly #stops: (() => void)[] = [];

  /** The private space this page is in, `null` when shared: see {@link Block}. */
  readonly #sealed: Private | null;

  private constructor(
    readonly space: Id<"spaces">,
    readonly page: Id<"pages">,
    sealed: boolean,
  ) {
    this.#sealed = sealed ? { space, written: new Written() } : null;
    this.lead = new Lead(this, this.#sealed);
    this.#pages = new Pages(
      (paginationOpts: PaginationOptions) =>
        new Opener(client.watchQuery(api.pages.blocks, { id: page, paginationOpts })),
      PAGE,
    );
  }

  static open(space: Id<"spaces">, page: Id<"pages">, sealed: boolean): Body {
    const body = new Body(space, page, sealed);
    const outline = client.watchQuery(api.pages.outline, { id: page });
    const readOutline = (): void => {
      try {
        const rows = outline.localQueryResult();
        if (rows === undefined || rows === body.#outline) return;
        body.#outline = rows;
        body.#order = [];
        body.#children = new Map();
        for (const row of rows)
          if (row.parent === undefined) body.#order = row.blocks;
          else body.#children.set(row.parent, row.blocks);
      } catch (error) {
        body.refused.write(error);
        return;
      }
      body.#whole();
    };
    const row = client.watchQuery(api.pages.get, { id: page });
    const readTitle = (): void => {
      try {
        const read = row.localQueryResult();
        if (read) body.lead.read(readable(read.page.title, read.page.sealed));
      } catch {
        return;
      }
    };
    body.#stops.push(
      row.onUpdate(readTitle),
      outline.onUpdate(readOutline),
      body.#pages.subscribe(() => body.#paged()),
    );
    readOutline();
    readTitle();
    return body;
  }

  get sealed(): boolean {
    return this.#sealed !== null;
  }

  close(): void {
    for (const stop of this.#stops.splice(0)) stop();
    this.lead.close();
    this.#pages.close();
  }

  block(id: BlockId): Block | undefined {
    return this.#blocks.get(id);
  }

  #paged(): void {
    const snapshot = this.#pages.snapshot;
    if (snapshot.status === "Failed") return this.refused.write(snapshot.error);
    const { pages, status } = snapshot;
    if (status === "CanLoadMore") {
      this.#pages.loadMore();
      return;
    }
    if (status === "LoadingFirstPage") return;
    this.whole.write(status === "Exhausted");
    const before = this.#read;
    this.#read = pages;
    if (before === undefined || this.#order === undefined || pages.length < before.length)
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
        if (this.#home.get(row._id) !== at || block.row === row) continue;
        if (!sameStanding(block.row, row)) placed = true;
        block.read(row);
      }
    }
    const laid = this.#laid;
    if (this.#grow(pages, before.length) || placed || laid === undefined) this.#walk();
    else this.#resume(laid);
  }

  #grow(pages: readonly (readonly Row[])[], from: number): boolean {
    let landed = false;
    for (let at = from; at < pages.length; at++)
      for (const row of pages[at] ?? []) {
        if (this.#home.has(row._id)) continue;
        this.#home.set(row._id, at);
        this.#blocks.set(row._id, new Block(row, this.#sealed));
        this.#arrived(row._id);
        landed ||= this.#laid?.skipped.has(row._id) === true;
        const resolve = this.#disclosed.get(row._id);
        if (resolve === undefined) continue;
        this.#disclosed.delete(row._id);
        resolve();
      }
    return landed;
  }

  #whole(): void {
    const pages = this.#read;
    if (this.#order === undefined || pages === undefined) return;
    this.#home.clear();
    for (const [at, page] of pages.entries())
      for (const row of page) if (!this.#home.has(row._id)) this.#home.set(row._id, at);
    const rows = pages.flatMap((page, at) => page.filter((row) => this.#home.get(row._id) === at));
    const held = new Set<BlockId>(rows.map((row) => row._id));
    for (const row of rows) {
      const block = this.#blocks.get(row._id);
      if (block === undefined) {
        this.#blocks.set(row._id, new Block(row, this.#sealed));
        this.#arrived(row._id);
      } else {
        block.read(row);
      }
    }
    for (const id of this.#blocks.keys()) {
      if (held.has(id)) continue;
      this.#blocks.delete(id);
      if (this.focused.get() === id) this.focused.write(null);
    }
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

  #held(id: BlockId): Promise<void> {
    if (this.#blocks.has(id)) return Promise.resolve();
    return new Promise((resolve) => this.#disclosed.set(id, resolve));
  }

  #walk(): void {
    const order = this.#order;
    if (order === undefined) return;
    const was = this.entries.get();
    const byId = new Map<string, Block>();
    for (const block of this.#blocks.values()) byId.set(block.id, block);
    let last: string | undefined;
    for (let at = was.length - 1; at >= 0 && last === undefined; at--) {
      const entry = was[at];
      if (entry?.kind === "block" && byId.has(entry.key)) last = entry.key;
    }
    const previous = new Map(was.map((entry) => [entry.key, entry]));
    const laid: Laid = {
      frames: [{ ids: order, at: 0, parent: null, depth: 0, number: 0 }],
      seen: new Set(),
      hidden: new Set(),
      skipped: new Set(),
      walked: [],
    };
    this.#pending(laid, null, 0, previous);
    const cut = this.#lay(laid, last, previous);
    if (cut !== undefined) laid.walked.length = cut;
    const next = this.#kept(was, laid.walked, laid.seen, laid.hidden, byId);
    this.#laid = next === laid.walked && cut === undefined ? laid : undefined;
    this.#headed();
    if (next.length === was.length && next.every((entry, at) => entry === was[at])) return;
    this.#index = new Map(next.map((entry, at) => [entry.id, at]));
    this.entries.write(next);
  }

  #headed(): void {
    const first = this.#order?.[0];
    const block = first === undefined ? undefined : this.#blocks.get(first);
    // An order whose first block has not loaded is not a page without a head: dropping the line
    // under the title would collapse the caret on it.
    if (first !== undefined && block === undefined) return;
    this.head.write(block?.row.type === "paragraph" ? block : undefined);
    const focusing = this.#focusing;
    if (focusing === undefined || !this.lead.holds(focusing.id)) return;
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
      const start = row.props.start;
      frame.number =
        row.type !== "numberedListItem"
          ? 0
          : frame.number !== 0
            ? frame.number + 1
            : typeof start === "number"
              ? start
              : 1;
      const { parent, depth, number } = frame;
      const kept = previous?.get(id);
      laid.walked.push(
        kept?.kind === "block" &&
          kept.id === id &&
          kept.parent === parent &&
          kept.depth === depth &&
          kept.number === number
          ? kept
          : { kind: "block", id, key: id, parent, depth, number },
      );
      this.#pending(laid, id, depth, previous);
      const children = this.#children.get(id) ?? [];
      if (row.type === "toggleListItem" && folded.has(id)) this.#hide(laid, children);
      else frames.push({ ids: children, at: 0, parent: id, depth: depth + 1, number: 0 });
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

  #hide(laid: Laid, ids: readonly BlockId[]): void {
    for (const id of ids) {
      if (laid.hidden.has(id)) continue;
      laid.hidden.add(id);
      this.#hide(laid, this.#children.get(id) ?? []);
    }
  }

  #kept(
    current: readonly Entry[],
    next: Entry[],
    seen: ReadonlySet<BlockId>,
    hidden: ReadonlySet<BlockId>,
    blocks: ReadonlyMap<string, Block>,
  ): Entry[] {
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
    if (input === null || focusing?.id !== block.id) return;
    this.#focusing = undefined;
    input.focus();
    block.place(focusing.caret.start, focusing.caret.end);
  }

  focus(id: BlockId, start: number, end = start): void {
    if (this.lead.holds(id)) {
      this.#focusing = undefined;
      this.lead.focus(start, end);
      return;
    }
    const block = this.#blocks.get(id);
    if (block?.input) {
      this.#focusing = undefined;
      block.input.focus();
      block.place(start, end);
      return;
    }
    this.#focusing = { id, caret: { start, end } };
    if (this.#index.has(id)) this.reveal?.(id);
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

  #intent<T>(run: () => Promise<T>): Promise<T | undefined> {
    const typing = [...this.#blocks.values()]
      .filter((block) => block.writer.pending)
      .map((block) => block.writer.settled.catch(() => undefined));
    const next = this.#serial.then(() => Promise.all(typing)).then(run);
    this.#serial = next.catch(() => undefined);
    return this.#track(next);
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
        previous = await this.#insert(parent, previous, row);
        if (this.#sealed !== null || row.content.marks.length === 0) continue;
        await this.#held(previous);
        await client.mutation(api.blocks.edit, { id: previous, content: row.content });
      }
      this.focus(previous, this.#blocks.get(previous)?.text.length ?? 0);
    });
  }

  /**
   * A new block after `after` under `parent`: a shared one's text plain (its marks are a later
   * edit, since an insert seeds characters alone), a private one's whole value sealed.
   */
  #insert(
    parent: BlockId | null,
    after: BlockId | null,
    row: { type: string; props: Props; content: Rich },
  ): Promise<BlockId> {
    const at = { space: this.space, page: this.page, parent, after, type: row.type };
    return this.#sealed === null
      ? client.mutation(api.blocks.insert, { ...at, props: row.props, text: row.content.text })
      : client.mutation(api.blocks.insert, {
          ...at,
          props: {},
          text: "",
          sealed: { content: row.content, props: row.props },
        });
  }

  /** The block a private split answered by its id's text, once its row has landed in the body. */
  #landed(text: string): Promise<BlockId> {
    const held = [...this.#blocks.keys()].find((id) => id === text);
    if (held !== undefined) return Promise.resolve(held);
    return new Promise((resolve) => this.#awaited.set(text, resolve));
  }

  #arrived(id: BlockId): void {
    const resolve = this.#awaited.get(id);
    if (resolve === undefined) return;
    this.#awaited.delete(id);
    resolve(id);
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
    // A command typed mid-line takes the space that set it off with it.
    const from = menu.start > 0 && text[menu.start - 1] === " " ? menu.start - 1 : menu.start;
    if (kind.type === "image" || kind.type === "divider") {
      if (strip !== "") void this.#track(block.type(text.slice(0, from) + text.slice(end)));
      if (kind.type === "image") return void this.pick();
      void this.#intent(async () => {
        await this.#insert(this.#entry(block.id)?.parent ?? null, block.id, {
          type: "divider",
          props: {},
          content: { text: "", marks: [] },
        });
        this.focus(block.id, from);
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
      await this.#setNow(block.id, kind.type, kind.props);
      this.focus(block.id, from);
    });
  }

  #props(id: BlockId, type: string, props: Props): Props {
    return turned(this.#blocks.get(id)?.row.props ?? {}, type, props);
  }

  #convert(block: Block, type: string, props: Props, strip: string): void {
    const full = this.#props(block.id, type, props);
    const sealed = this.#sealed;
    void this.#intent(() => {
      if (sealed === null)
        return client.mutation(api.blocks.convert, { id: block.id, type, props: full, strip });
      const { content } = block.value(block.text).value;
      return written(sealed, block, {
        type,
        value: { content: stripped(content, strip) ?? content, props: full },
      });
    });
  }

  #setNow(id: BlockId, type: string, props: Props): Promise<null> {
    return this.#write(id, type, this.#props(id, type, props));
  }

  #write(id: BlockId, type: string, props: Props): Promise<null> {
    const sealed = this.#sealed;
    const block = this.#blocks.get(id);
    if (sealed === null || block === undefined)
      return client.mutation(api.blocks.set, { id, type, props });
    const { value } = block.value(block.text);
    return written(sealed, block, { type, value: { ...value, props } });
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

  #next(row: Row): { type: string; props: Props } {
    if (!lists.has(row.type)) return { type: "paragraph", props: paragraph };
    return {
      type: row.type,
      props: row.type === "checkListItem" ? { ...row.props, checked: false } : row.props,
    };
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
    const sealed = this.#sealed;
    void this.#intent(async () => {
      const split = { id: block.id, at, next: this.#next(row), base: text };
      const created =
        sealed === null
          ? await client.mutation(api.blocks.split, split)
          : await this.#landed(await this.#split(sealed, block, split));
      this.focus(created, 0);
      if (rest.length === 0 || sealed !== null) return;
      await this.#held(created);
      await client.mutation(api.blocks.edit, {
        id: created,
        content: { text: tail, marks: rest },
      });
    });
  }

  /** Enter in a private block: it keeps the text before `at` of `base`, a new block the rest. */
  #split(
    sealed: Private,
    block: Block,
    { at, next, base }: { at: number; next: { type: string; props: Props }; base: string },
  ): Promise<BlockId> {
    const { type, value } = block.value(base);
    const { head, tail } = cut(value.content, at, base);
    const kept = { type, value: { ...value, content: head } };
    return sealed.written.write(
      block.id,
      kept,
      client.mutation(api.blocks.sealedSplit, {
        space: sealed.space,
        id: block.id,
        type: next.type,
        head: kept.value,
        tail: { content: tail, props: next.props },
      }),
    );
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
    const sealed = this.#sealed;
    void this.#intent(async () => {
      if (sealed === null) await client.mutation(api.blocks.merge, { id: block.id, into: into.id });
      else {
        const { content } = block.value(block.text).value;
        const target = into.value(into.text);
        const joins = {
          type: target.type,
          value: { ...target.value, content: joined(target.value.content, content) },
        };
        await sealed.written.write(
          into.id,
          joins,
          client.mutation(api.blocks.sealedMerge, {
            space: sealed.space,
            id: block.id,
            into: into.id,
            sealed: joins.value,
          }),
        );
      }
      this.focus(into.id, at);
    });
  }

  indent(id: BlockId): void {
    void this.#intent(() => client.mutation(api.blocks.indent, { id }));
  }

  outdent(id: BlockId): void {
    void this.#intent(() => client.mutation(api.blocks.outdent, { id }));
  }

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

  mark(key: string, value: Value, block = this.focusedBlock()): void {
    if (block === undefined) return;
    const { start, end } = block.selection;
    if (start >= end) return;
    const clear = value === true && this.marked(block, key);
    const sealed = this.#sealed;
    void this.#intent(() =>
      sealed === null
        ? client.mutation(api.blocks.mark, {
            id: block.id,
            base: block.text,
            from: start,
            to: end,
            key,
            value: clear ? null : value,
          })
        : this.#mark(sealed, block, start, end, key, clear ? null : value),
    );
  }

  /** A mark over the UTF-16 offsets `from` to `to` of a private block's text, or cleared on `null`. */
  #mark(sealed: Private, block: Block, from: number, to: number, key: string, mark: Value) {
    const { type, value } = block.value(block.text);
    const { text, marks } = value.content;
    const [start = 0, end = 0] = [from, to].map((at) => scalarAt(text, at));
    return written(sealed, block, {
      type,
      value: { ...value, content: { text, marks: marked(marks, start, end, key, mark) } },
    });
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
   * New top-level paragraphs of `first` and then `rest` after `after` (first when null), each
   * insert made as the one before it answers its id: the ids, in order.
   */
  place(
    after: BlockId | null,
    first: string,
    rest: readonly string[],
  ): [Promise<BlockId>, ...Promise<BlockId>[]] {
    const row = (text: string) => ({
      type: "paragraph",
      props: paragraph,
      content: { text, marks: [] },
    });
    const head = this.#insert(null, after, row(first));
    const ids: [Promise<BlockId>, ...Promise<BlockId>[]] = [head];
    let previous = head;
    for (const text of rest) {
      previous = previous.then((at) => this.#insert(null, at, row(text)));
      ids.push(previous);
    }
    void this.#track(previous);
    return ids;
  }

  /** Deletes the block `id`, which this device inserted and nothing else holds yet. */
  discard(id: BlockId): void {
    void this.#track(client.mutation(api.blocks.remove, { ids: [id] }));
  }

  /**
   * The head joined to the title ({@link Lead}): its children move to the top level after it, last
   * first so they keep their order, and it is deleted. Answers `true` once both are written.
   */
  join(block: Block): Promise<true | undefined> {
    const children = [...(this.#children.get(block.id) ?? [])].reverse();
    return this.#intent(async () => {
      for (const id of children) await client.mutation(api.blocks.outdent, { id });
      await client.mutation(api.blocks.remove, { ids: [block.id] });
      return true as const;
    });
  }

  append(): void {
    const last = this.#order?.at(-1);
    const tail = last === undefined ? undefined : this.#blocks.get(last);
    if (tail !== undefined && tail.row.type === "paragraph" && tail.text === "") {
      this.focus(tail.id, 0);
      return;
    }
    void this.#intent(async () => {
      const created = await this.#insert(null, last ?? null, {
        type: "paragraph",
        props: paragraph,
        content: { text: "", marks: [] },
      });
      this.focus(created, 0);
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
    const above = rest[gap - 1];
    const first = above !== undefined && rest[gap]?.parent === above.id;
    const parent = first ? above.id : (above?.parent ?? null);
    if (parent !== null && this.#within(parent, drag.id)) return;
    const after = first ? null : (above?.id ?? null);
    void this.#intent(() => client.mutation(api.blocks.move, { id: drag.id, parent, after }));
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

  stored(upload: Upload): void {
    this.#uploads = this.#uploads.filter((candidate) => candidate !== upload);
    this.#walk();
  }
}
