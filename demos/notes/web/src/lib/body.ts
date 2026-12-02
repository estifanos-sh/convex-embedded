import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";
import { ConvexError, type Value } from "convex/values";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { Pages } from "../../../lib/pages";
import { marked, mapped, scalarAt, utf16, type Mark } from "../../../lib/rich";
import {
  lists,
  matching,
  paragraph,
  shortcuts,
  solid,
  turned,
  type Kind,
  type Props,
} from "../../../lib/kinds";
import { caretOf, edge, move, moves, replace, textOf, type Caret } from "../editor/text";
import { Block, type BlockRow, type Holder } from "./block";
import { Signal } from "../../../lib/signal";
import { Upload } from "./upload";

type BlockId = Id<"blocks">;

/** Where the body's writes stand, for the save indicator. */
export type EditorStatus = {
  /** A keystroke or an intent is still being written. */
  saving: boolean;
  error: { code?: string; message: string } | null;
};

/** A key pressed while an intent from the keyboard is landing. */
export type Stroke = { readonly key: string; readonly shift: boolean };

/** A block where the list shows it: how deep, under which parent, and its number in a list. */
export type Entry = {
  readonly id: BlockId;
  /** The block's first id, kept while its row is refiled under its hosted id. */
  readonly key: string;
  readonly parent: BlockId | null;
  readonly depth: number;
  readonly number: number;
  /** A toggle hiding what is under it. */
  readonly collapsed: boolean;
};

/** The slash menu: the block it was typed in, where its `/` stands, what follows it, the pick. */
export type Slash = {
  readonly id: BlockId;
  readonly start: number;
  readonly query: string;
  readonly index: number;
};

/** What the body tells the app about a file it stores. */
export type UploadNotice = {
  fileName: string;
  phase: "queued" | "local" | "failed";
  token: string;
};

/** Copied blocks on the clipboard, under this type beside their plain text. */
export const blocksType = "application/x-convex-embedded-notes-blocks";

/** A copied block: what a paste inserts. */
type Copied = { type: string; props: Props; text: string; marks: Mark[] };

export const PAGE = 64;
const idle: EditorStatus = { saving: false, error: null };
const none: ReadonlySet<BlockId> = new Set();

function failure(error: unknown): { code?: string; message: string } {
  const message = error instanceof Error ? error.message : String(error);
  if (error instanceof ConvexError) {
    const data: unknown = error.data;
    if (typeof data === "object" && data !== null && "code" in data) {
      const code = data.code;
      if (typeof code === "string") return { code, message: `${code}: ${message}` };
    }
  }
  return { message };
}

/**
 * Where the split at `at` of `text` stands once the input shows `now`: what a click let the person
 * type at it went into the block they still saw whole, before it.
 */
function cut(text: string, now: string, at: number): number {
  let prefix = 0;
  while (prefix < text.length && prefix < now.length && text[prefix] === now[prefix]) prefix++;
  if (inside(text, prefix)) prefix--;
  let suffix = 0;
  while (
    suffix + prefix < text.length &&
    suffix + prefix < now.length &&
    text[text.length - 1 - suffix] === now[now.length - 1 - suffix]
  )
    suffix++;
  if (inside(now, now.length - suffix)) suffix--;
  if (at < prefix) return at;
  if (at > text.length - suffix) return at + now.length - text.length;
  return now.length - suffix;
}

function inside(text: string, at: number): boolean {
  const unit = text.charCodeAt(at);
  return unit >= 0xdc00 && unit <= 0xdfff;
}

/** The marks of `text` at and after its UTF-16 offset `at`, counted from there. */
function rest(text: string, marks: readonly Mark[], at: number): Mark[] {
  const cut = Array.from(text.slice(0, at)).length;
  return marks.flatMap((mark) =>
    mark.to > cut ? [{ ...mark, from: Math.max(mark.from, cut) - cut, to: mark.to - cut }] : [],
  );
}

function decodeCopied(input: unknown): Copied[] | undefined {
  if (!Array.isArray(input)) return undefined;
  const copied: Copied[] = [];
  for (const item of input) {
    if (typeof item !== "object" || item === null) return undefined;
    const { type, props, text, marks } = item;
    if (typeof type !== "string" || typeof text !== "string" || !Array.isArray(marks))
      return undefined;
    if (typeof props !== "object" || props === null) return undefined;
    copied.push({ type, props, text, marks });
  }
  return copied;
}

/**
 * A document's body as its rows of blocks, each shown by its own native input and written by the
 * block functions (`demos/notes/convex/blocks.ts`): a keystroke is one `blocks:edit` of its block,
 * and Enter, Backspace at a block's start, indenting, moving, formatting and uploads are each one
 * intent the handler carries out on the rows. The editor renders what the rows hold and keeps the
 * caret; it never computes text, marks or placement itself.
 */
export class Body implements Holder {
  readonly entries = new Signal<readonly Entry[]>([]);
  readonly loaded = new Signal(false);
  readonly status = new Signal<EditorStatus>(idle);
  readonly slash = new Signal<Slash | undefined>(undefined);
  readonly selected = new Signal<ReadonlySet<BlockId>>(none);
  readonly uploads = new Signal<readonly Upload[]>([]);
  /** The formatting bar asks for a link's address. */
  readonly linking = new Signal(false);
  readonly #blocks = new Map<BlockId, Block>();
  readonly #collapsed = new Set<BlockId>();
  readonly #writing = new Set<Block>();
  /** The picked images this device stored, by the address their blocks name. */
  readonly #previews = new Map<string, string>();
  readonly #stops: (() => void)[] = [];
  #order: BlockId[] | undefined;
  /** The blocks this device made, each watched for the id it is filed under once its insert settles. */
  readonly #made = new Map<
    BlockId,
    { stop: () => void; answer: () => BlockId | null | undefined; block?: Block; left?: true }
  >();
  /** The pages the rows were last read from, each the same array while none of its rows moved. */
  #pages: readonly (readonly BlockRow[])[] | undefined;
  /** The page each row is read from: the first that holds it, as a row can stand in two a moment. */
  readonly #home = new Map<BlockId, number>();
  #index = new Map<BlockId, number>();
  /** Every intent, run one after another in the order they were made. */
  #intents: Promise<unknown> = Promise.resolve();
  #running = 0;
  #error: EditorStatus["error"] = null;
  /** Where the caret goes once its block's input is in the page. */
  #focus: { id: BlockId; caret: Caret } | undefined;
  /**
   * The keys pressed since an intent from the keyboard began, played once it lands: into the block
   * a split or merge moves the caret to, and against the block's new type after a convert, so a
   * fast typist's next keys follow the Enter instead of landing in the block they left.
   */
  #held: Stroke[] | undefined;
  /** Keys held when a click took the caret: played where their intent lands, the caret then given back. */
  #owed: { keys: Stroke[]; at: { id: BlockId; caret: Caret } | undefined } | undefined;
  /** The times the caret went back to the person: an intent begun before one does not take it. */
  #clicks = 0;
  /**
   * What tells a resolved intent's rows have reached the editor: a write can resolve before the
   * page watch delivers it, and a held key decides by the row it lands on.
   */
  #landing: (() => boolean) | undefined;
  /** The latest intent that holds keys: only it plays them. */
  #turn = 0;
  /** The latest such intent has not resolved. */
  #awaiting = false;
  /**
   * The block and caret the person last had, or a landing or a replayed key last left: put back
   * when a move takes the input from them, and read in place of the input's own selection while
   * keys replay, which an input moved in the page loses to the start.
   */
  #caret: { id: BlockId; caret: Caret } | undefined;
  /**
   * The caret of a block an indent or outdent is moving, which the move's render puts back once:
   * the person's own caret move or a failed move cancels it.
   */
  #carried: { id: BlockId; caret: Caret } | undefined;
  /** Where a block selection grows from. */
  #anchor: BlockId | undefined;

  constructor(
    private readonly client: ConvexEmbeddedClient,
    readonly space: Id<"spaces">,
    readonly page: Id<"pages">,
    private readonly notify: (notice: UploadNotice) => void,
  ) {}

  open(): void {
    const outline = this.client.watchQuery(api.pages.outline, { id: this.page });
    const readOutline = (): void => {
      try {
        const order = outline.localQueryResult();
        if (order === undefined) return;
        this.#order = order;
        this.#read();
      } catch (error) {
        this.failed(error);
      }
    };
    this.#stops.push(outline.onUpdate(readOutline));
    readOutline();
    const pages = new Pages<BlockRow>(
      (paginationOpts) =>
        this.client.watchQuery(api.pages.blocks, { id: this.page, paginationOpts }),
      PAGE,
    );
    const readPages = (): void => {
      const { pages: read, status, error } = pages.snapshot;
      if (error !== undefined) return this.failed(error);
      if (status === "CanLoadMore") pages.loadMore();
      if (status !== "Exhausted") return this.#withheld();
      this.#paged(read);
    };
    this.#stops.push(pages.subscribe(readPages));
    readPages();
  }

  /** Settles once every keystroke and intent made so far is written. */
  async flush(): Promise<void> {
    await Promise.allSettled([...this.#writing].map((block) => block.title.settled));
    await this.#intents;
  }

  async close(): Promise<void> {
    await this.flush();
    for (const stop of this.#stops.splice(0)) stop();
    for (const made of this.#made.values()) made.stop();
    this.#made.clear();
    for (const url of this.#previews.values()) URL.revokeObjectURL(url);
    this.#previews.clear();
  }

  block(id: BlockId): Block | undefined {
    return this.#blocks.get(id);
  }

  /** The block the list shows under the id `id` names, read off the page. */
  decode(id: string): Block | undefined {
    for (const entry of this.entries.get()) if (entry.id === id) return this.#blocks.get(entry.id);
    return undefined;
  }

  entry(id: BlockId): Entry | undefined {
    const at = this.#index.get(id);
    return at === undefined ? undefined : this.entries.get()[at];
  }

  /** The picked file an image block's `url` names, while this device shows it. */
  preview(url: string): string | undefined {
    return this.#previews.get(url);
  }

  attached(block: Block): void {
    if (this.#owed?.at?.id === block.id) this.#play();
    const focus = this.#focus;
    if (focus?.id !== block.id || block.element?.isConnected !== true) return;
    this.#focus = undefined;
    this.#land(block, focus.caret);
  }

  writing(block: Block, writing: boolean): void {
    if (writing) this.#writing.add(block);
    else this.#writing.delete(block);
    this.#status();
  }

  failed(error: unknown): void {
    this.#error = failure(error);
    this.#status();
  }

  /** The person's caret is at `caret` of `id`, or out of the editor (`undefined`). */
  caret(at: { id: BlockId; caret: Caret } | undefined): void {
    this.#carried = undefined;
    this.#caret = at;
  }

  release(): void {
    this.#clicks++;
    const keys = this.#held;
    if (keys !== undefined && keys.length > 0)
      this.#owed = { keys: [...(this.#owed?.keys ?? []), ...keys], at: this.#focus ?? this.#caret };
    this.#focus = undefined;
    this.#held = undefined;
  }

  #reach(clicks: number, id: BlockId, caret: Caret): void {
    if (clicks === this.#clicks) this.focus(id, caret);
    else if (this.#owed !== undefined) this.#owed.at = { id, caret };
  }

  #play(): void {
    const owed = this.#owed;
    if (owed === undefined || this.#awaiting || this.#landing !== undefined) return;
    const { at } = owed;
    const block =
      at === undefined || this.entry(at.id) === undefined ? undefined : this.#blocks.get(at.id);
    if (block !== undefined && block.element?.isConnected !== true) return;
    this.#owed = undefined;
    const person = this.#typing();
    const back = person?.caret;
    if (block !== undefined && at !== undefined) {
      this.#caret = at;
      block.focus(at.caret);
    }
    this.#held = owed.keys;
    this.#replay();
    const rest = this.#holding;
    if (rest !== undefined) {
      this.#clicks++;
      this.#held = undefined;
      if (rest.length > 0) this.#owed = { keys: rest, at: this.#caret };
    }
    if (block === undefined || person === undefined || back === undefined) return;
    this.#caret = { id: person.id, caret: back };
    person.focus(back);
  }

  /**
   * The list was rendered: a block whose input a move took out of the page and put back has lost
   * the caret, which goes back where the person had it.
   */
  rendered(): void {
    const focus = this.#focus;
    const waiting = focus === undefined ? undefined : this.#blocks.get(focus.id);
    if (focus !== undefined && waiting?.element?.isConnected === true) {
      this.#focus = undefined;
      this.#land(waiting, focus.caret);
      return;
    }
    const moved = this.#carried;
    if (moved !== undefined) {
      this.#carried = undefined;
      this.#blocks.get(moved.id)?.focus(moved.caret);
      return;
    }
    const at = this.#caret;
    const active = document.activeElement;
    if (at === undefined || (active !== null && active !== document.body)) return;
    this.#blocks.get(at.id)?.focus(at.caret);
  }

  /** Puts the caret at `caret` of `id` now, or once its input is in the page. */
  focus(id: BlockId, caret: Caret): void {
    const block = this.#blocks.get(id);
    if (block?.element?.isConnected === true) {
      this.#focus = undefined;
      this.#land(block, caret);
      return;
    }
    this.#focus = { id, caret };
  }

  /** Takes `stroke` to play once the caret lands, while an intent moving it is in flight. */
  hold(stroke: Stroke): boolean {
    const held = this.#held;
    const printable =
      stroke.key.length === 1 ||
      (stroke.key.length === 2 && (stroke.key.codePointAt(0) ?? 0) > 0xffff);
    if (
      held === undefined ||
      (!printable && !moves.has(stroke.key) && !["Enter", "Backspace", "Tab"].includes(stroke.key))
    ) {
      this.#carried = undefined;
      return false;
    }
    held.push(stroke);
    return true;
  }

  /**
   * An arrow key at `caret` of `block` that leaves its input: up or down from its first or last
   * line, left from its start or right from its end, to the next block that shows text. Answers
   * whether it moved the caret there; within the input the browser moves it.
   */
  arrow(block: Block, key: string, caret: Caret, shift: boolean): boolean {
    const element = block.element;
    if (element === null || shift) return false;
    const collapsed = caret.start === caret.end;
    const up = key === "ArrowUp" || key === "ArrowLeft";
    const leaves =
      key === "ArrowUp" || key === "ArrowDown"
        ? edge(element, caret, up)
        : key === "ArrowLeft"
          ? collapsed && caret.start === 0
          : key === "ArrowRight" && collapsed && caret.end === textOf(element).length;
    if (!leaves) return false;
    const next = up ? this.previous(block.id) : this.following(block.id);
    if (next === undefined) return false;
    const at = up ? next.text.length : 0;
    this.focus(next.id, { start: at, end: at });
    return true;
  }

  /** Whether `block`'s row left the document. */
  #gone(block: Block): boolean {
    return this.#blocks.get(block.id) !== block;
  }

  /** The block the caret is in, or else the one the person last had it in, focused again. */
  #typing(): Block | undefined {
    const id = document.activeElement?.closest("[data-block]")?.getAttribute("data-block");
    const active = id === null || id === undefined ? undefined : this.decode(id);
    if (active !== undefined) return active;
    const at = this.#caret;
    const last = at === undefined ? undefined : this.#blocks.get(at.id);
    if (at !== undefined) last?.focus(at.caret);
    return last;
  }

  /** `#held` as an intent in the loop of {@link Body.#replay} may have set it, past TypeScript's narrowing. */
  get #holding(): Stroke[] | undefined {
    return this.#held;
  }

  #land(block: Block, caret: Caret): void {
    this.#caret = { id: block.id, caret };
    block.focus(caret);
    if (this.#landing === undefined && !this.#awaiting) this.#replay();
  }

  /**
   * Plays the held keys into the block the caret is in. A key that starts another such intent
   * holds again, and the keys after it wait with it.
   */
  #replay(): void {
    const held = this.#held;
    if (held === undefined) return;
    this.#held = undefined;
    for (let at = 0; at < held.length; at++) {
      const pending = this.#holding;
      if (pending !== undefined) {
        pending.push(...held.slice(at));
        return;
      }
      const stroke = held[at];
      const block = this.#typing();
      const element = block?.element;
      if (
        stroke === undefined ||
        block === undefined ||
        element === null ||
        element === undefined
      ) {
        return;
      }
      const known = this.#caret?.id === block.id ? this.#caret.caret : undefined;
      if (known !== undefined) block.focus(known);
      const caret = known ?? caretOf(element) ?? { start: 0, end: 0 };
      const slash = this.slash.get();
      const kind =
        slash?.id === block.id && (stroke.key === "Enter" || stroke.key === "Tab")
          ? matching(slash.query)[slash.index]
          : undefined;
      if (slash?.id === block.id && (stroke.key === "ArrowUp" || stroke.key === "ArrowDown")) {
        this.pick(stroke.key === "ArrowDown" ? 1 : -1, matching(slash.query).length);
      } else if (kind !== undefined) {
        if (kind.type === "image") this.unslash();
        else this.choose(kind);
      } else if (stroke.key === "Tab") {
        if (stroke.shift) this.outdent(block, caret);
        else this.indent(block, caret);
      } else if (stroke.key === "Enter" && !stroke.shift && block.row.type !== "codeBlock") {
        this.enter(block, caret);
      } else if (stroke.key === "Backspace" && caret.start === caret.end && caret.start === 0) {
        this.backspace(block);
      } else if (moves.has(stroke.key)) {
        if (this.arrow(block, stroke.key, caret, stroke.shift)) continue;
        move(stroke.key, stroke.shift);
        this.#caret = { id: block.id, caret: caretOf(element) ?? caret };
      } else {
        const inserted =
          stroke.key === "Enter" ? "\n" : stroke.key === "Backspace" ? "" : stroke.key;
        const removed =
          stroke.key === "Backspace" && caret.start === caret.end
            ? { start: caret.start - 1, end: caret.end }
            : caret;
        replace(element, removed, inserted);
        const after = caretOf(element) ?? caret;
        this.#caret = { id: block.id, caret: after };
        this.typed(block, after);
      }
    }
  }

  /** Holds the keys pressed until `intent` lands, playing them where the caret is if it fails. */
  #moving(intent: () => Promise<unknown>, landed: () => boolean = () => true): void {
    this.#held ??= [];
    const turn = ++this.#turn;
    this.#awaiting = true;
    this.#landing = undefined;
    void this.#run(async () => ({ answer: await intent() })).then((done) => {
      if (turn !== this.#turn) return;
      this.#awaiting = false;
      if (done === undefined || done.answer === false) this.#carried = undefined;
      if (done === undefined || done.answer === false || landed()) this.#settled();
      else this.#landing = landed;
    });
  }

  /**
   * The held keys play once no caret is still to be placed: a caret asked for a block the list
   * does not show is dropped, as that block's input will not come, and one already in the page lands.
   */
  #settled(): void {
    this.#landing = undefined;
    this.#play();
    const focus = this.#focus;
    if (focus === undefined || this.entry(focus.id) === undefined) {
      this.#focus = undefined;
      return this.#replay();
    }
    const block = this.#blocks.get(focus.id);
    if (block?.element?.isConnected !== true) return;
    this.#focus = undefined;
    this.#land(block, focus.caret);
  }

  /** Whether the caret an intent asked for is placed, or its block is in the list to place it in. */
  get #placed(): boolean {
    const focus = this.#focus ?? this.#owed?.at;
    return focus === undefined || this.entry(focus.id) !== undefined;
  }

  /** The pages answered a list the editor does not read yet: no block lays a row until the next. */
  #withheld(): void {
    this.#pages = undefined;
    for (const block of this.#blocks.values()) block.outdated();
  }

  /**
   * The pages as they answered: a keystroke edits one row of one page, which keeps every other row
   * and page, so only the pages that moved are read, and the list is laid out again only when a
   * row's place in it changed. A row that joined, left or moved between rows reads every page.
   */
  #paged(pages: readonly (readonly BlockRow[])[]): void {
    const before = this.#pages;
    this.#pages = pages;
    if (before === undefined || this.#order === undefined || pages.length !== before.length)
      return this.#whole(pages);
    let placed = false;
    for (const [at, page] of pages.entries()) {
      const was = before[at];
      if (page === was) continue;
      if (was === undefined || page.length !== was.length) return this.#whole(pages);
      for (const [index, row] of page.entries())
        if (row._id !== was[index]?._id) return this.#whole(pages);
      for (const row of page) {
        const block = this.#blocks.get(row._id);
        if (block === undefined) return this.#whole(pages);
        if (this.#home.get(row._id) !== at || block.row === row) continue;
        if (!Body.#same(block.row, row)) placed = true;
        block.read(row);
      }
    }
    if (placed) this.#layout();
    if (this.#landing?.() === true) this.#settled();
  }

  /** Whether two reads of a row stand in the list alike: its type, its number's start, its children. */
  static #same(left: BlockRow, right: BlockRow): boolean {
    const was = left.children.blocks ?? [];
    const now = right.children.blocks ?? [];
    return (
      left.type === right.type &&
      left.props.start === right.props.start &&
      was.length === now.length &&
      was.every((id, at) => id === now[at])
    );
  }

  /** Every row of `pages`, each once, read whole. */
  #whole(pages: readonly (readonly BlockRow[])[]): void {
    this.#home.clear();
    for (const [at, page] of pages.entries())
      for (const row of page) if (!this.#home.has(row._id)) this.#home.set(row._id, at);
    this.#read();
  }

  /**
   * The rows as the editor shows them, taken once both reads answered: each from the pages' latest
   * answer, never a copy kept from an earlier one, which the writes since would have outdated.
   * While a shown block this device made has left them before its watch named its refiled row, only
   * the blocks the pages show under their own ids read theirs, and that block reads its row once
   * named.
   */
  #read(): void {
    const order = this.#order;
    const pages = this.#pages;
    if (order === undefined || pages === undefined) return;
    const rows = pages.flatMap((page, at) => page.filter((row) => this.#home.get(row._id) === at));
    const held = new Set<BlockId>(rows.map((row) => row._id));
    const unnamed = [...this.#made].flatMap(([minted, made]) => {
      const block = this.#blocks.get(minted);
      return made.answer() === undefined &&
        made.left === undefined &&
        block !== undefined &&
        !held.has(minted)
        ? [block]
        : [];
    });
    if (unnamed.length > 0) {
      for (const block of unnamed) block.outdated();
      for (const row of rows) this.#blocks.get(row._id)?.read(row);
      return;
    }
    const refiled = this.#refiled(held);
    for (const row of rows) {
      const block = this.#blocks.get(row._id) ?? refiled.get(row._id);
      if (block === undefined)
        this.#blocks.set(
          row._id,
          new Block(this, row, (id, content) =>
            this.client.mutation(api.blocks.edit, { id, content }),
          ),
        );
      else {
        this.#blocks.set(row._id, block);
        block.read(row);
      }
    }
    for (const id of this.#blocks.keys()) if (!held.has(id)) this.#blocks.delete(id);
    for (const [hosted, block] of refiled) this.#moved(block.minted, hosted);
    this.#layout();
    if (this.#landing?.() === true) this.#settled();
    const selected = this.selected.get();
    if ([...selected].some((id) => !held.has(id)))
      this.selected.write(new Set([...selected].filter((id) => held.has(id))));
    this.loaded.write(true);
  }

  /**
   * The blocks whose rows this device inserted and the deployment has settled: the store refiles
   * such a row under its hosted id in one transaction (`docs/spec/storage/ids.md, Settled`), and
   * `pages:block` answers the id a minted one is filed under now, so the block keeps its
   * input, its text and its place.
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
      if (now === null) {
        if (this.#focus?.id === minted) this.#focus = undefined;
      } else if (made.block === undefined) this.#moved(minted, now);
      else refiled.set(now, made.block);
    }
    return refiled;
  }

  /** Follows the block `id`, which this device made, until the id it is filed under changes. */
  #follow(id: BlockId): BlockId {
    if (!id.includes("|") || this.#made.has(id)) return id;
    const query = this.client.watchQuery(api.pages.block, { id });
    const stop = query.onUpdate(() => this.#read());
    this.#made.set(id, {
      stop,
      answer: () => {
        try {
          return query.localQueryResult();
        } catch (error) {
          this.failed(error);
          return id;
        }
      },
    });
    return id;
  }

  /** A block this device made left by its own write: the pages drop it with no refile to wait for. */
  #left(id: BlockId): void {
    const made = this.#made.get(id);
    if (made === undefined) return;
    made.left = true;
    this.#read();
  }

  /** What the body held under `minted` now names `hosted`. */
  #moved(minted: BlockId, hosted: BlockId): void {
    if (this.#focus?.id === minted) this.#focus = { ...this.#focus, id: hosted };
    if (this.#caret?.id === minted) this.#caret = { ...this.#caret, id: hosted };
    if (this.#carried?.id === minted) this.#carried = { ...this.#carried, id: hosted };
    if (this.#owed?.at?.id === minted) this.#owed.at = { ...this.#owed.at, id: hosted };
    if (this.#anchor === minted) this.#anchor = hosted;
    if (this.#collapsed.delete(minted)) this.#collapsed.add(hosted);
    const slash = this.slash.get();
    if (slash?.id === minted) this.slash.write({ ...slash, id: hosted });
    const selected = this.selected.get();
    if (selected.has(minted))
      this.selected.write(new Set([...selected].map((id) => (id === minted ? hosted : id))));
    for (const upload of this.uploads.get()) upload.moved(minted, hosted);
  }

  /**
   * Keeps in `next` the blocks `current` showed whose rows are still held but which no order
   * reaches: the outline and the pages answer apart, so a row moved or refiled reads for a moment
   * as under no order, and dropping it would take its input, and the caret, out of the page.
   */
  #kept(
    current: readonly Entry[],
    next: Entry[],
    seen: ReadonlySet<BlockId>,
    hidden: ReadonlySet<BlockId>,
  ): Entry[] {
    const after = new Map<BlockId | undefined, Entry[]>();
    const blocks = new Map<string, Block>();
    for (const block of this.#blocks.values()) blocks.set(block.key, block);
    let anchor: BlockId | undefined;
    for (const entry of current) {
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

  /** The entries in the list's order, a collapsed toggle hiding what is under it. */
  #layout(): void {
    const order = this.#order ?? [];
    const walked: Entry[] = [];
    const seen = new Set<BlockId>();
    const hidden = new Set<BlockId>();
    const folded: BlockId[] = [];
    const walk = (ids: readonly BlockId[], parent: BlockId | null, depth: number): void => {
      let number = 0;
      for (const id of ids) {
        const block = this.#blocks.get(id);
        if (block === undefined || seen.has(id)) continue;
        seen.add(id);
        const { row } = block;
        const start = row.props.start;
        number =
          row.type !== "numberedListItem"
            ? 0
            : number !== 0
              ? number + 1
              : typeof start === "number"
                ? start
                : 1;
        const collapsed = this.#collapsed.has(id);
        walked.push({ id, key: block.key, parent, depth, number, collapsed });
        if (collapsed) folded.push(...(row.children.blocks ?? []));
        else walk(row.children.blocks ?? [], id, depth + 1);
      }
    };
    walk(order, null, 0);
    for (const id of folded) {
      const block = this.#blocks.get(id);
      if (block === undefined || seen.has(id) || hidden.has(id)) continue;
      hidden.add(id);
      folded.push(...(block.row.children.blocks ?? []));
    }
    if (this.#focus !== undefined && hidden.has(this.#focus.id)) this.#focus = undefined;
    const current = this.entries.get();
    const next = this.#kept(current, walked, seen, hidden);
    const same =
      current.length === next.length &&
      current.every((entry, at) => {
        const other = next[at];
        return (
          other !== undefined &&
          entry.id === other.id &&
          entry.parent === other.parent &&
          entry.depth === other.depth &&
          entry.number === other.number &&
          entry.collapsed === other.collapsed
        );
      });
    if (same) return;
    this.#index = new Map(next.map((entry, at) => [entry.id, at]));
    this.entries.write(next);
  }

  #status(): void {
    const saving = this.#running > 0 || this.#writing.size > 0;
    const current = this.status.get();
    if (current.saving === saving && current.error === this.#error) return;
    this.status.write({ saving, error: this.#error });
  }

  /** Runs `intent` after every keystroke and intent before it, its failure shown if it fails. */
  #run<T>(intent: () => Promise<T>): Promise<T | undefined> {
    this.#running++;
    this.#error = null;
    this.#status();
    const run = this.#intents.then(async () => {
      await Promise.allSettled([...this.#writing].map((block) => block.title.settled));
      try {
        return await intent();
      } catch (error) {
        this.#error = failure(error);
        return undefined;
      } finally {
        this.#running--;
        this.#status();
      }
    });
    this.#intents = run;
    return run;
  }

  /** The order `parent` holds (the body's when null). */
  #siblings(parent: BlockId | null): readonly BlockId[] {
    if (parent === null) return this.#order ?? [];
    return this.#blocks.get(parent)?.row.children.blocks ?? [];
  }

  /** The block that shows text before `id` in the list. */
  previous(id: BlockId): Block | undefined {
    const entries = this.entries.get();
    for (let at = (this.#index.get(id) ?? 0) - 1; at >= 0; at--) {
      const block = this.#blocks.get(entries[at]?.id ?? id);
      if (block !== undefined && !solid.has(block.row.type)) return block;
    }
    return undefined;
  }

  /** The block that shows text after `id` in the list. */
  following(id: BlockId): Block | undefined {
    const entries = this.entries.get();
    for (let at = (this.#index.get(id) ?? entries.length) + 1; at < entries.length; at++) {
      const block = this.#blocks.get(entries[at]?.id ?? id);
      if (block !== undefined && !solid.has(block.row.type)) return block;
    }
    return undefined;
  }

  /**
   * The input of `block` changed with the caret at `caret`: its text is written, and a markdown
   * shortcut at its start or a slash opens what they ask for.
   */
  typed(block: Block, caret: Caret): void {
    const text = block.input();
    if (!this.#shortcut(block, text, caret)) this.#slashed(block, text, caret);
  }

  /** A slash at a block's start or after a space opens the menu; anything else closes it. */
  #slashed(block: Block, text: string, caret: Caret): void {
    const before = text.slice(0, caret.start);
    const start = before.lastIndexOf("/");
    const query = start < 0 ? undefined : before.slice(start + 1);
    const open =
      query !== undefined &&
      caret.start === caret.end &&
      (start === 0 || /\s/.test(before[start - 1] ?? "")) &&
      !/\s/.test(query);
    const current = this.slash.get();
    if (!open) {
      if (current !== undefined) this.slash.write(undefined);
      return;
    }
    if (current?.id === block.id && current.start === start && current.query === query) return;
    this.slash.write({ id: block.id, start, query, index: 0 });
  }

  /** Moves the slash menu's pick by `by` among `count` entries. */
  pick(by: number, count: number): void {
    const current = this.slash.get();
    if (current === undefined || count === 0) return;
    this.slash.write({ ...current, index: (current.index + by + count) % count });
  }

  dismiss(): void {
    this.slash.write(undefined);
  }

  /**
   * A markdown shortcut typed at the start of a paragraph: the block becomes its kind, the input
   * dropping the prefix now so keystrokes typed before the convert lands diff against the
   * stripped text.
   */
  #shortcut(block: Block, text: string, caret: Caret): boolean {
    if (block.row.type !== "paragraph" || caret.start !== caret.end) return false;
    const prefix = text.slice(0, caret.start);
    const kind = shortcuts.get(prefix);
    if (kind === undefined) return false;
    this.dismiss();
    block.show(text.slice(prefix.length), { start: 0, end: 0 });
    this.#moving(
      () =>
        this.client.mutation(api.blocks.convert, {
          id: block.id,
          type: kind.type,
          props: turned(block.row.props, kind.type, kind.props),
          strip: prefix,
        }),
      () => block.row.type === kind.type || this.#gone(block),
    );
    return true;
  }

  /** The slash's block, with the `/` and what was typed after it dropped from its text. */
  unslash(): Block | undefined {
    const open = this.slash.get();
    if (open === undefined) return undefined;
    this.slash.write(undefined);
    const block = this.#blocks.get(open.id);
    if (block === undefined) return undefined;
    const typed = block.text;
    const end = Math.min(block.caret?.end ?? typed.length, typed.length);
    if (open.start < end)
      block.show(typed.slice(0, open.start) + typed.slice(end), {
        start: open.start,
        end: open.start,
      });
    return block;
  }

  /** The slash menu's choice: the block becomes `kind`, the `/` and what follows leaving its text. */
  choose(kind: Kind): void {
    const open = this.slash.get();
    if (open === undefined) return;
    const block = this.#blocks.get(open.id);
    if (block === undefined) return this.dismiss();
    if (open.start === 0 && kind.type !== "divider") {
      this.slash.write(undefined);
      const typed = block.text;
      const end = Math.min(block.caret?.end ?? typed.length, typed.length);
      const strip = typed.slice(0, end);
      this.#moving(
        () =>
          this.client.mutation(api.blocks.convert, {
            id: block.id,
            type: kind.type,
            props: turned(block.row.props, kind.type, kind.props),
            strip,
          }),
        () => block.row.type === kind.type || this.#gone(block),
      );
      return;
    }
    this.unslash();
    if (kind.type !== "divider") return this.set(block.id, kind.type, kind.props);
    void this.#run(async () =>
      this.#follow(
        await this.client.mutation(api.blocks.insert, {
          space: this.space,
          page: this.page,
          parent: this.entry(block.id)?.parent ?? null,
          after: block.id,
          type: "divider",
          props: {},
          text: "",
        }),
      ),
    );
  }

  /** Enter at `caret`: an empty list item leaves its list, anything else splits there. */
  enter(block: Block, caret: Caret): void {
    const { row } = block;
    let text = block.text;
    if (caret.start !== caret.end) {
      text = text.slice(0, caret.start) + text.slice(caret.end);
      block.show(text, { start: caret.start, end: caret.start });
    }
    if (text === "" && lists.has(row.type)) {
      if ((this.entry(block.id)?.depth ?? 0) > 0) this.outdent(block, caret);
      else this.set(block.id, "paragraph", {});
      return;
    }
    const at = caret.start;
    const clicks = this.#clicks;
    const next = lists.has(row.type)
      ? {
          type: row.type,
          props: row.type === "checkListItem" ? { ...row.props, checked: false } : row.props,
        }
      : { type: "paragraph", props: paragraph };
    this.#moving(
      async () => {
        const now = block.text;
        const split = cut(text, now, at);
        const content = block.row.content;
        const marks = content.text === now ? rest(now, content.marks, split) : [];
        const created = this.#follow(
          await this.client.mutation(api.blocks.split, {
            id: block.id,
            at: split,
            next,
            base: now,
          }),
        );
        this.#reach(clicks, created, { start: 0, end: 0 });
        if (marks.length > 0) {
          try {
            await this.client.mutation(api.blocks.edit, {
              id: created,
              content: { text: now.slice(split), marks },
            });
          } catch (error) {
            this.failed(error);
          }
        }
      },
      () => this.#placed,
    );
  }

  /** Backspace at a block's start: a block other than a paragraph becomes one, a paragraph joins the one before. */
  backspace(block: Block): void {
    if (block.row.type !== "paragraph") {
      this.set(block.id, "paragraph", {});
      return;
    }
    const into = this.previous(block.id);
    if (into === undefined) return;
    const at = into.text.length;
    const clicks = this.#clicks;
    this.#moving(
      async () => {
        await this.client.mutation(api.blocks.merge, { id: block.id, into: into.id });
        this.#left(block.id);
        this.#reach(clicks, into.id, { start: at, end: at });
      },
      () => this.#blocks.get(block.id) !== block,
    );
  }

  /** Delete at a block's end: the next block that shows text joins it. */
  join(block: Block): void {
    const next = this.following(block.id);
    if (next === undefined) return;
    const at = block.text.length;
    const clicks = this.#clicks;
    this.#moving(
      async () => {
        await this.client.mutation(api.blocks.merge, { id: next.id, into: block.id });
        this.#left(next.id);
        this.#reach(clicks, block.id, { start: at, end: at });
      },
      () => this.#blocks.get(next.id) !== next,
    );
  }

  indent(block: Block, caret: Caret): void {
    const { parent } = block.row;
    if (this.#siblings(parent ?? null)[0] === block.id) return;
    this.#caret = { id: block.id, caret };
    this.#carried = { id: block.id, caret };
    this.#moving(
      () => this.client.mutation(api.blocks.indent, { id: block.id }),
      () => block.row.parent !== parent || this.#gone(block),
    );
  }

  outdent(block: Block, caret: Caret): void {
    const { parent } = block.row;
    if (parent === undefined) return;
    this.#caret = { id: block.id, caret };
    this.#carried = { id: block.id, caret };
    this.#moving(
      () => this.client.mutation(api.blocks.outdent, { id: block.id }),
      () => block.row.parent !== parent || this.#gone(block),
    );
  }

  /** Whether `key` covers every character from `start` to `end` of the block's row. */
  marked(block: Block, key: string, caret: Caret): boolean {
    const { text, marks } = block.row.content;
    if (caret.end <= caret.start || text !== block.text) return false;
    const covered = new Uint8Array(caret.end - caret.start);
    for (const mark of marks) {
      if (mark.key !== key || mark.value === null || mark.value === false) continue;
      const from = Math.max(utf16(text, mark.from), caret.start);
      const to = Math.min(utf16(text, mark.to), caret.end);
      for (let at = from; at < to; at++) covered[at - caret.start] = 1;
    }
    return covered.every((value) => value === 1);
  }

  /** Sets `key` to `value` over the selection, or clears it there when it is already set throughout. */
  mark(block: Block, caret: Caret, key: string, value: Value = true): void {
    if (caret.start === caret.end) return;
    const clear = value === true && this.marked(block, key, caret);
    const { text, marks } = block.view;
    const [from, to] = [caret.start, caret.end].map((at) =>
      scalarAt(text, mapped(text, block.text, at)),
    );
    void this.#run(() =>
      this.client.mutation(api.blocks.edit, {
        id: block.id,
        content: { text, marks: marked(marks, from ?? 0, to ?? 0, key, clear ? null : value) },
      }),
    );
  }

  set(id: BlockId, type: string, props: Props): void {
    const block = this.#blocks.get(id);
    if (block === undefined) return;
    this.#moving(
      () =>
        this.client.mutation(api.blocks.set, {
          id,
          type,
          props: turned(block.row.props, type, props),
        }),
      () => block.row.type === type || this.#gone(block),
    );
  }

  check(id: BlockId): void {
    const row = this.#blocks.get(id)?.row;
    if (row === undefined) return;
    void this.#run(() =>
      this.client.mutation(api.blocks.set, {
        id,
        type: row.type,
        props: { ...row.props, checked: row.props.checked !== true },
      }),
    );
  }

  toggle(id: BlockId): void {
    if (!this.#collapsed.delete(id)) this.#collapsed.add(id);
    this.#layout();
  }

  /** A paragraph at the end of the body, where a click below the last block writes. */
  append(): void {
    const last = this.#order?.at(-1);
    const tail = last === undefined ? undefined : this.#blocks.get(last);
    if (tail !== undefined && tail.row.type === "paragraph" && tail.text === "") {
      this.focus(tail.id, { start: 0, end: 0 });
      return;
    }
    void this.#run(async () => {
      const created = this.#follow(
        await this.client.mutation(api.blocks.insert, {
          space: this.space,
          page: this.page,
          parent: null,
          after: last ?? null,
          type: "paragraph",
          props: paragraph,
          text: "",
        }),
      );
      this.focus(created, { start: 0, end: 0 });
    });
  }

  /** Whether `target` is `id` or sits beneath it. */
  #within(id: BlockId, target: BlockId | null): boolean {
    for (let at = target; at !== null; at = this.entry(at)?.parent ?? null)
      if (at === id) return true;
    return false;
  }

  /**
   * Moves `id`, with everything under it, to the gap before or after `target`: the first child of
   * the block above the gap when that block's children follow it, else after it beside it, or first
   * with nothing above; as the Swift and Kotlin editors place a drop. A drop inside its own
   * children moves nothing.
   */
  move(id: BlockId, target: BlockId, side: "before" | "after"): void {
    const rest = this.entries.get().filter((entry) => entry.id !== id);
    const at = rest.findIndex((entry) => entry.id === target);
    if (id === target || at < 0) return;
    const gap = at + (side === "after" ? 1 : 0);
    const above = rest[gap - 1];
    const first = above !== undefined && rest[gap]?.parent === above.id;
    const parent = first ? above.id : (above?.parent ?? null);
    if (this.#within(id, parent)) return;
    const after = first ? null : (above?.id ?? null);
    void this.#run(() => this.client.mutation(api.blocks.move, { id, parent, after }));
  }

  /** Selects `id` alone, or with `extend` every block from where the selection grew to `id`. */
  select(id: BlockId, extend = false): void {
    const anchor = extend ? (this.#anchor ?? id) : id;
    this.#anchor = anchor;
    const from = this.#index.get(anchor);
    const to = this.#index.get(id);
    if (from === undefined || to === undefined) return;
    const ids = this.entries
      .get()
      .slice(Math.min(from, to), Math.max(from, to) + 1)
      .map((entry) => entry.id);
    this.selected.write(new Set(ids));
  }

  /** Moves the selection's free end one block toward `by` (−1 up, 1 down). */
  extend(by: number): void {
    const selected = this.selected.get();
    const anchor = this.#anchor;
    if (anchor === undefined || selected.size === 0) return;
    const indices = [...selected].map((id) => this.#index.get(id) ?? 0);
    const low = Math.min(...indices);
    const high = Math.max(...indices);
    const head = (this.#index.get(anchor) ?? low) === low ? high : low;
    const entries = this.entries.get();
    const next = entries[Math.max(0, Math.min(entries.length - 1, head + by))];
    if (next !== undefined) this.select(next.id, true);
  }

  clear(): void {
    if (this.selected.get().size > 0) this.selected.write(none);
  }

  /** The selected blocks in the list's order, each without those under a selected parent. */
  get chosen(): BlockId[] {
    const selected = this.selected.get();
    return this.entries
      .get()
      .filter((entry) => {
        if (!selected.has(entry.id)) return false;
        for (let at = entry.parent; at !== null; at = this.entry(at)?.parent ?? null)
          if (selected.has(at)) return false;
        return true;
      })
      .map((entry) => entry.id);
  }

  /** The selected blocks as the clipboard holds them: their text, and the blocks themselves. */
  copy(): { text: string; blocks: string } {
    const copied: Copied[] = this.chosen.flatMap((id) => {
      const row = this.#blocks.get(id)?.row;
      return row === undefined
        ? []
        : [{ type: row.type, props: row.props, text: row.content.text, marks: row.content.marks }];
    });
    return {
      text: copied.map((block) => block.text).join("\n"),
      blocks: JSON.stringify(copied),
    };
  }

  remove(): void {
    const ids = this.chosen;
    this.selected.write(none);
    if (ids.length === 0) return;
    void this.#run(async () => {
      await this.client.mutation(api.blocks.remove, { ids });
      for (const id of ids) this.#left(id);
    });
  }

  /** Every selected block turned into `type`. */
  turn(type: string, props: Props): void {
    for (const id of this.chosen) this.set(id, type, props);
  }

  /**
   * Pastes copied blocks (or each line of `text` as a paragraph) after `after`, the end of the
   * body when it is null: each block with its marks.
   */
  paste(after: BlockId | null, blocks: string, text: string): void {
    let copied: Copied[] | undefined;
    try {
      copied = blocks === "" ? undefined : decodeCopied(JSON.parse(blocks));
    } catch {
      copied = undefined;
    }
    const rows: Copied[] =
      copied ??
      text
        .split(/\r?\n/)
        .map((line) => ({ type: "paragraph", props: paragraph, text: line, marks: [] }));
    const parent = after === null ? null : (this.entry(after)?.parent ?? null);
    void this.#run(async () => {
      let previous = after ?? this.#order?.at(-1) ?? null;
      for (const row of rows) {
        const created = this.#follow(
          await this.client.mutation(api.blocks.insert, {
            space: this.space,
            page: this.page,
            parent,
            after: previous,
            type: row.type,
            props: row.props,
            text: row.text,
          }),
        );
        if (row.marks.length > 0)
          await this.client.mutation(api.blocks.edit, {
            id: created,
            content: { text: row.text, marks: row.marks },
          });
        previous = created;
      }
      const end = rows.at(-1)?.text.length ?? 0;
      if (previous !== null) this.focus(previous, { start: end, end });
    });
  }

  /** Stores each file and places it as a block after `after` (the end of the body when null). */
  async upload(files: readonly File[], after: BlockId | null): Promise<void> {
    const last = after ?? this.#order?.at(-1) ?? null;
    const parent = last === null ? null : (this.entry(last)?.parent ?? null);
    let previous: BlockId | null = last;
    for (const file of files) {
      let width = 0;
      let height = 0;
      let preview: string | undefined;
      if (file.type.startsWith("image/")) {
        try {
          const bitmap = await createImageBitmap(file);
          width = bitmap.width;
          height = bitmap.height;
          bitmap.close();
          preview = URL.createObjectURL(file);
        } catch {
          preview = undefined;
        }
      }
      const upload = new Upload(
        this.client,
        this.space,
        this.page,
        file,
        parent,
        previous,
        preview,
        width,
        height,
      );
      if (preview !== undefined) this.#previews.set(upload.url, preview);
      this.uploads.write([...this.uploads.get(), upload]);
      const id = await this.store(upload);
      if (id !== undefined) previous = this.decode(id)?.id ?? previous;
    }
  }

  /** Stores `upload` (again, after a refusal): the block takes its place once placed. */
  async store(upload: Upload): Promise<string | undefined> {
    return this.#stored(upload);
  }

  async #stored(upload: Upload): Promise<string | undefined> {
    this.notify({ fileName: upload.file.name, phase: "queued", token: upload.token });
    const id = await upload.store();
    if (id === undefined) {
      this.notify({ fileName: upload.file.name, phase: "failed", token: upload.token });
      return undefined;
    }
    this.notify({ fileName: upload.file.name, phase: "local", token: upload.token });
    this.uploads.write(this.uploads.get().filter((held) => held !== upload));
    return id;
  }

  /** Gives up on a refused upload: the picked file is let go. */
  discard(upload: Upload): void {
    this.uploads.write(this.uploads.get().filter((held) => held !== upload));
    if (upload.preview === undefined) return;
    this.#previews.delete(upload.url);
    URL.revokeObjectURL(upload.preview);
  }
}
