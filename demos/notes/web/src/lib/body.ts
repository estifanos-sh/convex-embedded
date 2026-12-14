import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";
import type { FunctionReturnType } from "convex/server";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import type { Blocks } from "../../../lib/blocks";

import { Pages } from "../../../lib/pages";
import { covered, type Mark, type MarkValue } from "../../../lib/rich";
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
} from "../../../lib/kinds";
import { chosen, dropped, Outline } from "../../../lib/outline";
import { edge, textOf, type Caret } from "../editor/text";
import { Block, opened, type BlockRow, type Holder } from "./block";
import { Signal } from "../../../lib/signal";
import { Upload } from "./upload";
import type { Failure, Failures } from "../../../lib/failure";

type BlockId = Id<"blocks">;

/** Where the body's writes stand, for the save indicator. */
export type EditorStatus =
  | { readonly kind: "saved" }
  | { readonly kind: "unsaved" }
  | { readonly kind: "failed"; readonly error: Failure };

/** A block where the list shows it: how deep, under which parent, and its number in a list. */
export type Entry = {
  readonly id: BlockId;
  /** The block's key, the same while its insert's optimistic row becomes the row it landed. */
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
const saved: EditorStatus = { kind: "saved" };
const none: ReadonlySet<BlockId> = new Set();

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
 * A page's body as its rows of blocks, each shown by its own native input and written through
 * {@link Blocks}: a keystroke is one edit of its block, and Enter, Backspace at a block's start,
 * indenting, moving, formatting and uploads are each one intent carried out on the rows. The editor renders what the rows hold and keeps the
 * caret; it never computes text, marks or placement itself.
 */
export class Body implements Holder {
  readonly entries = new Signal<readonly Entry[]>([]);
  readonly loaded = new Signal(false);
  readonly status = new Signal<EditorStatus>(saved);
  readonly slash = new Signal<Slash | undefined>(undefined);
  readonly selected = new Signal<ReadonlySet<BlockId>>(none);
  readonly uploads = new Signal<readonly Upload[]>([]);
  /** The formatting bar asks for a link's address. */
  readonly linking = new Signal(false);
  #blocks = new Map<BlockId, Block>();
  /** Every block by its key, so a block keeps its input while its row's id lands. */
  readonly #keyed = new Map<string, Block>();
  readonly #collapsed = new Set<BlockId>();
  readonly #writing = new Set<Block>();
  /** The picked images this device stored, by the address their blocks name. */
  readonly #previews = new Map<string, string>();
  readonly #stops: (() => void)[] = [];
  #outline: Outline | undefined;
  /** The pages the rows were last read from, each the same array while none of its rows moved. */
  #pages: readonly (readonly BlockRow[])[] | undefined;
  #index = new Map<BlockId, number>();
  /** Every intent still to settle. */
  readonly #intents = new Set<Promise<unknown>>();
  #running = 0;
  /** The failure shown: a block's, until that block writes again, or an intent's or a read's, until the next intent. */
  #failure: { error: Failure; block: Block | undefined } | undefined;
  /** Where the caret goes once the input of the block keyed `key` is in the page. */
  #focus: { key: string; caret: Caret } | undefined;
  /** Where a block selection grows from. */
  #anchor: BlockId | undefined;

  constructor(
    private readonly client: ConvexEmbeddedClient,
    private readonly blocks: Blocks,
    readonly page: Id<"pages">,
    private readonly notify: (notice: UploadNotice) => void,
    private readonly failures: Failures,
  ) {}

  open(): void {
    const outline = this.client.watchQuery(api.pages.outline, { id: this.page });
    const pages = new Pages<BlockRow>(
      (paginationOpts) =>
        this.client.watchQuery(api.pages.blocks, { id: this.page, paginationOpts }),
      PAGE,
    );
    const sync = (): void => {
      while (pages.snapshot.status === "CanLoadMore" && pages.loadMore()) {}
      let rows: FunctionReturnType<typeof api.pages.outline> | undefined;
      try {
        rows = outline.localQueryResult();
      } catch (error) {
        this.failed(error);
        return;
      }
      const outlineMoved = rows !== this.#outline?.rows;
      if (outlineMoved) this.#outline = rows === undefined ? undefined : new Outline(rows);
      const snapshot = pages.snapshot;
      if (snapshot.status === "Failed") return this.failed(snapshot.error);
      if (rows === undefined || snapshot.status === "LoadingFirstPage") return this.#unload();
      if (snapshot.status !== "Exhausted") return this.#withheld();
      this.#paged(snapshot.pages, outlineMoved);
    };
    this.#stops.push(outline.onUpdate(sync), pages.subscribe(sync));
    sync();
  }

  /** Settles once every keystroke and intent made so far is written. */
  async flush(): Promise<void> {
    await Promise.allSettled([...this.#writing].map((block) => block.title.settled));
    await Promise.allSettled(this.#intents);
  }

  async close(): Promise<void> {
    await this.flush();
    for (const stop of this.#stops.splice(0)) stop();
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
    const focus = this.#focus;
    if (focus?.key !== block.key || block.element?.isConnected !== true) return;
    this.#focus = undefined;
    block.focus(focus.caret);
  }

  writing(block: Block, writing: boolean): void {
    if (writing) this.#writing.add(block);
    else this.#writing.delete(block);
    if (this.#failure?.block === block && !block.title.failed) this.#failure = undefined;
    this.#status();
  }

  failed(error: unknown, block?: Block): void {
    this.#failure = { error: this.failures.decode(error), block };
    this.#status();
  }

  /** Puts the caret at `caret` of `id` now, or once its input is in the page. */
  focus(id: BlockId, caret: Caret): void {
    const block = this.#blocks.get(id);
    if (block !== undefined) this.#aim(block.key, caret);
  }

  /** Puts the caret at `caret` of the block keyed `key` now, or once its input is in the page. */
  #aim(key: string, caret: Caret): void {
    const block = this.#keyed.get(key);
    if (block?.element?.isConnected === true) {
      this.#focus = undefined;
      block.focus(caret);
      return;
    }
    this.#focus = { key, caret };
  }

  /** The key a write names the block shown under `id` by; the body's place for none. */
  #named(id: BlockId | null): string | null {
    return id === null ? null : (this.#blocks.get(id)?.key ?? null);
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

  #unload(): void {
    this.#pages = undefined;
    this.#blocks = new Map();
    this.#keyed.clear();
    this.#index = new Map();
    if (this.entries.get().length > 0) this.entries.write([]);
    if (this.selected.get().size > 0) this.selected.write(none);
    if (this.slash.get() !== undefined) this.slash.write(undefined);
    if (this.loaded.get()) this.loaded.write(false);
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
  #paged(pages: readonly (readonly BlockRow[])[], outlineMoved: boolean): void {
    const before = this.#pages;
    const pagesMoved =
      before === undefined ||
      before.length !== pages.length ||
      pages.some((page, at) => page !== before[at]);
    if (!outlineMoved && !pagesMoved) return;
    this.#pages = pages;
    if (
      outlineMoved ||
      before === undefined ||
      this.#outline === undefined ||
      pages.length !== before.length
    )
      return this.#read();
    let placed = false;
    for (const [at, page] of pages.entries()) {
      const was = before[at];
      if (page === was) continue;
      if (was === undefined || page.length !== was.length) return this.#read();
      for (const [index, row] of page.entries())
        if (row._id !== was[index]?._id) return this.#read();
      for (const row of page) {
        const block = this.#blocks.get(row._id);
        if (block === undefined) return this.#read();
        if (block.row === row) continue;
        if (!Body.#same(block.row, row)) placed = true;
        block.read(row);
      }
    }
    if (placed) this.#layout();
  }

  /** Whether two reads of a row stand in the list alike: its type and its number's start. */
  static #same(left: BlockRow, right: BlockRow): boolean {
    return left.type === right.type && opened(left).props.start === opened(right).props.start;
  }

  /**
   * The rows as the editor shows them, taken once both reads answered: each from the pages' latest
   * answer, never a copy kept from an earlier one, which the writes since would have outdated.
   */
  #read(): void {
    const pages = this.#pages;
    if (this.#outline === undefined || pages === undefined) return;
    const held = new Map<BlockId, Block>();
    for (const page of pages)
      for (const row of page) {
        const block = this.#keyed.get(row.key);
        if (block === undefined) {
          const made = new Block(this, row, this.blocks);
          this.#keyed.set(row.key, made);
          held.set(row._id, made);
        } else {
          block.read(row);
          held.set(row._id, block);
        }
      }
    const keys = new Set([...held.values()].map((block) => block.key));
    for (const key of this.#keyed.keys()) if (!keys.has(key)) this.#keyed.delete(key);
    this.#blocks = held;
    this.#layout();
    const selected = this.selected.get();
    if ([...selected].some((id) => !held.has(id)))
      this.selected.write(new Set([...selected].filter((id) => held.has(id))));
    this.loaded.write(true);
  }

  /** The entries in the list's order, a collapsed toggle hiding what is under it. */
  #layout(): void {
    const outline = this.#outline;
    if (outline === undefined) return;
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
        number = numbered(number, block.row.type, block.props.start);
        const collapsed = this.#collapsed.has(id);
        walked.push({ id, key: block.key, parent, depth, number, collapsed });
        const children = outline.children(id);
        if (collapsed) folded.push(...children);
        else walk(children, id, depth + 1);
      }
    };
    walk(outline.order, null, 0);
    for (const id of folded) {
      const block = this.#blocks.get(id);
      if (block === undefined || seen.has(id) || hidden.has(id)) continue;
      hidden.add(id);
      folded.push(...outline.children(id));
    }
    const focus = this.#focus;
    const aimed = focus === undefined ? undefined : this.#keyed.get(focus.key);
    if (aimed !== undefined && hidden.has(aimed.id)) this.#focus = undefined;
    const current = this.entries.get();
    const same =
      current.length === walked.length &&
      current.every((entry, at) => {
        const other = walked[at];
        return (
          other !== undefined &&
          entry.id === other.id &&
          entry.key === other.key &&
          entry.parent === other.parent &&
          entry.depth === other.depth &&
          entry.number === other.number &&
          entry.collapsed === other.collapsed
        );
      });
    if (same) return;
    this.#index = new Map(walked.map((entry, at) => [entry.id, at]));
    this.entries.write(walked);
  }

  #status(): void {
    const failed = this.#failure;
    const next: EditorStatus =
      failed !== undefined
        ? { kind: "failed", error: failed.error }
        : this.#running > 0 || this.#writing.size > 0
          ? { kind: "unsaved" }
          : saved;
    const current = this.status.get();
    if (
      current.kind === next.kind &&
      (current.kind !== "failed" || next.kind !== "failed" || current.error === next.error)
    )
      return;
    this.status.write(next);
  }

  /**
   * Runs `intent` now, its failure shown if it fails. It calls its writes as it is made, as a
   * keystroke does: the client runs a device's writes in the order they were called and lays each
   * one's optimistic update at its call (docs/spec/mutations/optimistic.yaml, Plain), so the next
   * key lands in the rows the intent left.
   */
  #run<T>(intent: () => Promise<T>): Promise<T | undefined> {
    this.#running++;
    if (this.#failure?.block === undefined) this.#failure = undefined;
    this.#status();
    const run = (async () => {
      try {
        return await intent();
      } catch (error) {
        this.#failure = { error: this.failures.decode(error), block: undefined };
        return undefined;
      } finally {
        this.#running--;
        this.#status();
      }
    })();
    this.#intents.add(run);
    void run.finally(() => this.#intents.delete(run));
    return run;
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
    const open = caret.start === caret.end ? slashed(text, caret.start) : undefined;
    const current = this.slash.get();
    if (open === undefined) {
      if (current !== undefined) this.slash.write(undefined);
      return;
    }
    const { start, query } = open;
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
    const props = turned(block.props, kind.type, kind.props);
    void this.#run(async () => this.blocks.convert(block.key, kind.type, props, prefix));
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
    // A command typed mid-line takes the space that set it off with it.
    const from = open.start > 0 && typed[open.start - 1] === " " ? open.start - 1 : open.start;
    if (from < end) block.show(typed.slice(0, from) + typed.slice(end), { start: from, end: from });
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
      block.show(typed.slice(end), { start: 0, end: 0 });
      const props = turned(block.props, kind.type, kind.props);
      void this.#run(async () => this.blocks.convert(block.key, kind.type, props, strip));
      return;
    }
    this.unslash();
    if (kind.type !== "divider") return this.set(block.id, kind.type, kind.props);
    const parent = this.entry(block.id)?.parent ?? null;
    void this.#run(async () =>
      this.blocks.insert(
        {
          parent: this.#named(parent),
          after: block.key,
        },
        crypto.randomUUID(),
        "divider",
        {},
        "",
      ),
    );
  }

  /** Enter at `caret`: an empty list item leaves its list, anything else splits there. */
  enter(block: Block, caret: Caret): void {
    const { row, props } = block;
    let text = block.text;
    if (caret.start !== caret.end) {
      text = text.slice(0, caret.start) + text.slice(caret.end);
      block.show(text, { start: caret.start, end: caret.start });
    }
    if (text === "" && lists.has(row.type)) {
      if ((this.entry(block.id)?.depth ?? 0) > 0) this.outdent(block);
      else this.set(block.id, "paragraph", {});
      return;
    }
    const at = caret.start;
    const next = continued(row.type, props);
    const key = crypto.randomUUID();
    void this.#run(async () => {
      const now = block.text;
      const split = cut(text, now, at);
      const content = block.content;
      const marks = content.text === now ? rest(now, content.marks, split) : [];
      const made = this.blocks.split(block.key, split, key, next, now);
      this.#aim(key, { start: 0, end: 0 });
      const marked =
        marks.length > 0
          ? this.blocks.edit(key, { text: now.slice(split), marks: [...marks] })
          : null;
      await made;
      await marked;
    });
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
    void this.#run(async () => {
      const merged = this.blocks.merge(block.key, into.key);
      this.#aim(into.key, { start: at, end: at });
      await merged;
    });
  }

  /** Delete at a block's end: the next block that shows text joins it. */
  join(block: Block): void {
    const next = this.following(block.id);
    if (next === undefined) return;
    const at = block.text.length;
    void this.#run(async () => {
      const merged = this.blocks.merge(next.key, block.key);
      this.#aim(block.key, { start: at, end: at });
      await merged;
    });
  }

  indent(block: Block): void {
    const { parent } = block.row;
    if (this.#outline?.siblings(parent ?? null)[0] === block.id) return;
    void this.#run(async () => this.blocks.indent(block.key));
  }

  outdent(block: Block): void {
    if (block.row.parent === undefined) return;
    void this.#run(async () => this.blocks.outdent(block.key));
  }

  /** Whether `key` covers every character from `start` to `end` of the block's row. */
  marked(block: Block, key: string, caret: Caret): boolean {
    const { content } = block;
    return content.text === block.text && covered(content, key, caret.start, caret.end);
  }

  /** Sets `key` to `value` over the selection, or clears it there when it is already set throughout. */
  mark(block: Block, caret: Caret, key: string, value: MarkValue = true): void {
    if (caret.start === caret.end) return;
    const clear = value === true && this.marked(block, key, caret);
    const base = block.text;
    void this.#run(async () =>
      this.blocks.mark(block.key, base, caret.start, caret.end, key, clear ? null : value),
    );
  }

  set(id: BlockId, type: string, props: Props): void {
    const block = this.#blocks.get(id);
    if (block === undefined) return;
    const turnedProps = turned(block.props, type, props);
    void this.#run(async () => this.blocks.set(block.key, type, turnedProps));
  }

  check(id: BlockId): void {
    const block = this.#blocks.get(id);
    if (block === undefined) return;
    const { props } = block;
    const type = block.row.type;
    void this.#run(async () =>
      this.blocks.set(block.key, type, {
        ...props,
        checked: props.checked !== true,
      }),
    );
  }

  toggle(id: BlockId): void {
    if (!this.#collapsed.delete(id)) this.#collapsed.add(id);
    this.#layout();
  }

  /**
   * A paragraph at the end of the body, where a click below the last block or Enter in the title
   * writes, the caret in it as its optimistic row shows.
   */
  append(): void {
    const last = this.#outline?.order.at(-1);
    const tail = last === undefined ? undefined : this.#blocks.get(last);
    if (tail !== undefined && tail.row.type === "paragraph" && tail.text === "") {
      this.focus(tail.id, { start: 0, end: 0 });
      return;
    }
    const key = crypto.randomUUID();
    void this.#run(async () => {
      const after = this.#named(last ?? null);
      const made = this.blocks.insert({ parent: null, after }, key, "paragraph", paragraph, "");
      this.#aim(key, { start: 0, end: 0 });
      await made;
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
    const { parent, after } = dropped(rest, at + (side === "after" ? 1 : 0));
    const key = this.#named(id);
    if (key === null || this.#within(id, parent)) return;
    void this.#run(async () => this.blocks.move(key, this.#named(parent), this.#named(after)));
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
    return chosen(this.entries.get(), this.selected.get());
  }

  /** The selected blocks as the clipboard holds them: their text, and the blocks themselves. */
  copy(): { text: string; blocks: string } {
    const copied: Copied[] = this.chosen.flatMap((id) => {
      const block = this.#blocks.get(id);
      if (block === undefined) return [];
      const { text, marks } = block.content;
      return [{ type: block.row.type, props: block.props, text, marks }];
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
      await this.blocks.remove(ids.flatMap((id) => this.#named(id) ?? []));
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
    const start = after ?? this.#outline?.order.at(-1) ?? null;
    void this.#run(async () => {
      const under = this.#named(parent);
      let previous = this.#named(start);
      for (const row of rows) {
        const key = crypto.randomUUID();
        const made = this.blocks.insert(
          { parent: under, after: previous },
          key,
          row.type,
          row.props,
          row.text,
        );
        const marked =
          row.marks.length > 0
            ? this.blocks.edit(key, { text: row.text, marks: [...row.marks] })
            : null;
        previous = key;
        await made;
        await marked;
      }
      const end = rows.at(-1)?.text.length ?? 0;
      if (previous !== null) this.#aim(previous, { start: end, end });
    });
  }

  /** Stores each file and places it as a block after `after` (the end of the body when null). */
  async upload(files: readonly File[], after: BlockId | null): Promise<void> {
    const last = after ?? this.#outline?.order.at(-1) ?? null;
    const parent = this.#named(last === null ? null : (this.entry(last)?.parent ?? null));
    let previous = this.#named(last);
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
      const upload = new Upload(this.blocks, file, parent, previous, preview, width, height);
      if (preview !== undefined) this.#previews.set(upload.url, preview);
      this.uploads.write([...this.uploads.get(), upload]);
      if ((await this.store(upload)) !== undefined) previous = upload.token;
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
