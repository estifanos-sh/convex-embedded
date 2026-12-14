import type { Id } from "$convex/_generated/dataModel";
import { api } from "$convex/_generated/api";
import { ConvexError } from "convex/values";
import type { ComponentRef } from "react";
import type { TextInput } from "react-native";

import { decodeUploaded } from "../../lib/blocks";
import { Blocks } from "../../lib/blocks";
import {
  Editor,
  type BlockId,
  type Caret,
  type Copied,
  type Entry as Placed,
  type Holder,
  type Shown,
} from "../../lib/editor";
import type { Failure } from "../../lib/failure";
import { paragraph, type Kind } from "../../lib/kinds";
import type { Row } from "../../lib/opener";
import { mapped, typed, type MarkValue, type Rich } from "../../lib/rich";
import { Signal } from "../../lib/signal";
import { Title } from "../../lib/title";
import { unsealed } from "../../lib/workspace";
import { client, failures, upload } from "./client";
import { device, type Picked } from "./device";
import { Lead } from "./lead";

export type { BlockId } from "../../lib/editor";
export type { Row } from "../../lib/opener";

type Input = ComponentRef<typeof TextInput>;

/** A row of the list: a block where the outline places it, or a picked file still being stored after its block. */
export type Entry =
  | Placed
  | { kind: "upload"; id: string; key: string; depth: number; upload: Upload };

export type View = { readonly row: Row; readonly rich: Rich; readonly epoch: number };

export type Drag = { id: BlockId; moved: boolean; after: BlockId | null | undefined };

/** The span of `from` that `to` replaces, and what replaces it. */
function splice(from: string, to: string): { start: number; end: number; inserted: string } {
  let start = 0;
  while (start < from.length && start < to.length && from[start] === to[start]) start++;
  let tail = 0;
  while (
    tail + start < from.length &&
    tail + start < to.length &&
    from[from.length - tail - 1] === to[to.length - tail - 1]
  )
    tail++;
  return { start, end: from.length - tail, inserted: to.slice(start, to.length - tail) };
}

/**
 * The text a keystroke makes of `text` when the input reported `next` over `reported`, the text it
 * last reported, rather than over `text`: a native field refuses a text the app gives it while it
 * holds keystrokes the app has not read, so a keystroke typed in a burst after a rewrite (a
 * shortcut's prefix dropped, a slash command's query taken out) is laid onto the rewritten text.
 * Undefined when `next` is the smaller change from `text`.
 */
function rebased(
  text: string,
  reported: string,
  next: string,
): { text: string; caret: number } | undefined {
  if (reported === text) return undefined;
  const ours = splice(text, next);
  const theirs = splice(reported, next);
  if (
    theirs.end - theirs.start + theirs.inserted.length >=
    ours.end - ours.start + ours.inserted.length
  )
    return undefined;
  const start = mapped(text, reported, theirs.start);
  const end = Math.max(start, mapped(text, reported, theirs.end));
  return {
    text: text.slice(0, start) + theirs.inserted + text.slice(end),
    caret: start + theirs.inserted.length,
  };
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

function sameProps(left: Row["props"], right: Row["props"]): boolean {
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

export class Block implements Shown {
  row: Row;
  input: Input | null = null;
  selection: Caret = { start: 0, end: 0 };
  placing: Caret | undefined;
  /** The text the input last reported, which a keystroke it makes over a text it refused derives from. */
  reported: string;
  /** The text and marks the input was last rendered with. */
  #rendered: Rich | undefined;
  readonly writer: Title;
  readonly view: Signal<View>;

  /** @param blocks The page's writes, which seal a keystroke's text to its space. */
  constructor(
    private readonly holder: Holder<Block>,
    row: Row,
    blocks: Blocks,
  ) {
    this.row = row;
    this.reported = row.content.text;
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

  /** Where the caret stands in the input, while it is there. */
  get caret(): Caret | undefined {
    return this.input === null ? undefined : this.selection;
  }

  type(next: string): void {
    const view = this.view.get();
    this.view.write({ ...view, rich: typed(view.rich, view.rich.text, next) });
    const write = this.writer.type(next);
    this.holder.written(this, write);
    void write.then(
      () => {
        if (!this.writer.pending) this.read(this.row, true);
      },
      () => undefined,
    );
  }

  show(text: string, caret: Caret): void {
    this.placing = caret;
    this.selection = caret;
    this.type(text);
    this.reset();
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

  /**
   * Puts the caret at `caret` once the input shows the text this block holds: a write's
   * optimistic row can reach the block before the input renders it, and a native field keeps its
   * caret's distance from the end as its text grows.
   */
  aim(caret: Caret): void {
    this.selection = caret;
    if (this.#rendered === this.rich) this.place(caret.start, caret.end);
    else this.placing = caret;
  }

  /** The input now shows `rich`: a caret waiting for it is placed. */
  rendered(rich: Rich): void {
    this.#rendered = rich;
    if (this.placing !== undefined) this.place(this.placing.start, this.placing.end);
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
      this.state.write({ phase: "failed", failure: this.body.refusal(error) });
      return;
    }
    this.body.stored(this);
  }
}

/**
 * A page's body on a device: the shared {@link Editor} over blocks each shown by a native text
 * input, with the {@link Lead} field that shows the title and the head's line, dragged blocks,
 * picked images, and the turn menu.
 */
export class Body extends Editor<Block> {
  /** The list as it renders: the entries, each picked file still being stored after its block. */
  readonly list = new Signal<readonly Entry[]>([]);
  readonly focused = new Signal<BlockId | null>(null);
  readonly range = new Signal<string | null>(null);
  readonly drag = new Signal<Drag | null>(null);
  readonly viewing = new Signal<{ uri: string; aspect: number } | null>(null);
  readonly lead: Lead;
  readonly previews = new Map<string, string>();
  readonly heights = new Map<string, number>();
  reveal: ((key: string) => void) | undefined;

  #uploads: Upload[] = [];
  /** Where each row of the list stands, by its id. */
  #index = new Map<string, number>();
  #copied: Copied[] = [];
  readonly #stops: (() => void)[] = [];

  private constructor(
    readonly space: Id<"spaces">,
    page: Id<"pages">,
  ) {
    super(client, new Blocks(client, space, page), page, failures);
    this.lead = new Lead(this);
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
    body.#stops.push(
      row.onUpdate(readTitle),
      body.entries.subscribe(() => body.#listed()),
    );
    body.open();
    readTitle();
    return body;
  }

  close(): void {
    for (const stop of this.#stops.splice(0)) stop();
    super.close();
    this.lead.close();
  }

  protected make(row: Row): Block {
    return new Block(this, row, this.blocks);
  }

  protected reach(block: Block, caret: Caret): boolean {
    if (this.lead.holds(block.id)) {
      this.lead.focus(caret.start, caret.end);
      return true;
    }
    if (block.input === null) return false;
    block.input.focus();
    block.aim(caret);
    return true;
  }

  protected unreached(block: Block): void {
    this.reveal?.(block.id);
  }

  /** The entries with each picked file still being stored laid after the block it follows. */
  #listed(): void {
    const entries = this.entries.get();
    const focused = this.focused.get();
    if (focused !== null && this.block(focused) === undefined) this.focused.write(null);
    const was = new Map(this.list.get().map((entry) => [entry.key, entry]));
    const listed: Entry[] = [];
    const pending = (after: BlockId | null, depth: number): void => {
      for (const upload of this.#uploads) {
        if (upload.after !== after) continue;
        const key = upload.picked.token;
        const kept = was.get(key);
        listed.push(
          kept?.kind === "upload" && kept.depth === depth
            ? kept
            : { kind: "upload", id: key, key, depth, upload },
        );
      }
    };
    pending(null, 0);
    for (const entry of entries) {
      listed.push(entry);
      pending(entry.id, entry.depth);
    }
    this.#index = new Map(listed.map((entry, at) => [entry.id, at]));
    this.list.write(listed);
  }

  attach(block: Block, input: Input | null): void {
    block.input = input;
    if (input !== null) this.attached(block);
  }

  focusedBlock(): Block | undefined {
    const id = this.focused.get();
    return id === null ? undefined : this.block(id);
  }

  selectionChanged(block: Block, selection: Caret): void {
    block.selection = selection;
    if (this.focused.get() === block.id) this.range.write(spanOf(selection));
  }

  focusChanged(block: Block, focused: boolean): void {
    if (focused) {
      this.focused.write(block.id);
      this.range.write(spanOf(block.selection));
      this.clear();
    } else if (this.focused.get() === block.id) {
      this.focused.write(null);
      this.range.write(null);
      const menu = this.menu.get();
      if (menu?.mode === "slash" && menu.id === block.id) this.menu.write(null);
    }
  }

  /**
   * The input of `block` now shows `next`: lines pasted into it become blocks, a tab indents it,
   * and anything else is written as typed, a shortcut or a slash opening what they ask for.
   */
  changed(block: Block, next: string): void {
    const reported = block.reported;
    block.reported = next;
    const base = block.text;
    if (next === base) return;
    const kept = rebased(base, reported, next);
    if (kept !== undefined) {
      const caret = { start: kept.caret, end: kept.caret };
      block.show(kept.text, caret);
      this.typed(block, kept.text, caret);
      return;
    }
    const code = block.row.type === "codeBlock";
    if (next.includes("\n") && !code) {
      this.#paste(block, base, next);
      return;
    }
    const cursor = cursorAfter(base, next);
    if (!code && next.length === base.length + 1 && next[cursor - 1] === "\t") {
      block.reset();
      this.indent(block);
      return;
    }
    block.selection = { start: cursor, end: cursor };
    block.type(next);
    this.typed(block, next, block.selection);
  }

  #paste(block: Block, base: string, next: string): void {
    const copied = this.#copied.map((row) => row.text).join("\n");
    const at = cursorAfter(base, next);
    let prefix = 0;
    while (prefix < base.length && base[prefix] === next[prefix]) prefix++;
    if (this.#copied.length > 0 && next.slice(prefix, at) === copied) {
      block.reset();
      this.insert(block.id, this.#copied);
      return;
    }
    const [first = "", ...rest] = next.split("\n");
    block.type(first);
    this.insert(
      block.id,
      rest.map((text) => ({ type: "paragraph", props: paragraph, text, marks: [] })),
    );
  }

  /** Opens the turn menu over the selected blocks, or the focused one. */
  turning(): void {
    const selected = this.chosen;
    const focused = this.focused.get();
    const ids = selected.length > 0 ? selected : focused === null ? [] : [focused];
    if (ids.length > 0) this.menu.write({ mode: "turn", ids });
  }

  choose(kind: Kind): void {
    if (kind.type !== "image") return super.choose(kind);
    if (this.menu.get()?.mode === "slash") this.unslash();
    else this.dismiss();
    void this.pick();
  }

  /**
   * A keystroke in the {@link Lead}'s head line, the caret then at `cursor` in it, written as
   * typed: a slash command opens the menu as in any block; no shortcut opens there.
   */
  key(block: Block, next: string, cursor: number): void {
    block.selection = { start: cursor, end: cursor };
    block.type(next);
    this.slashed(block, next, block.selection);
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
        this.blocks.insert({ parent: null, after: previous }, key, "paragraph", paragraph, text),
      );
      previous = key;
    }
    if (aim && previous !== null) this.aim(previous, { start: 0, end: 0 });
    void this.run(() => Promise.all(written));
    return head;
  }

  /** Deletes the block keyed `key`, which this device inserted and nothing else holds yet. */
  discard(key: string): void {
    void this.run(() => this.blocks.remove([key]));
  }

  /**
   * The head joined to the title ({@link Lead}): its children move to the top level after it, last
   * first so they keep their order, and it is deleted. Answers `true` once both are written.
   */
  dissolve(block: Block): Promise<true | undefined> {
    const children = [...this.children(block.id)].reverse().flatMap((id) => this.named(id) ?? []);
    return this.run(async () => {
      await Promise.all([
        ...children.map((key) => this.blocks.outdent(key)),
        this.blocks.remove([block.key]),
      ]);
      return true as const;
    });
  }

  lift(id: BlockId): void {
    this.drag.write({ id, moved: false, after: undefined });
  }

  over(dy: number): void {
    const drag = this.drag.get();
    if (drag === null) return;
    const entries = this.list.get();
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
        if (entry.kind === "block" && !this.within(drag.id, entry.id)) after = entry.id;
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
    const rest = this.entries.get().filter((entry) => !this.within(drag.id, entry.id));
    const gap = drag.after === null ? 0 : rest.findIndex((entry) => entry.id === drag.after) + 1;
    if (gap >= 0) this.moveTo(drag.id, gap);
  }

  copy(): void {
    this.#copied = this.copied;
    device.copy(this.#copied.map((row) => row.text).join("\n"));
  }

  /** Sets `key` to `value` over the selection of `block`, the focused block by default. */
  format(key: string, value: MarkValue, block = this.focusedBlock()): void {
    if (block !== undefined) this.mark(block, block.selection, key, value);
  }

  async pick(): Promise<void> {
    const picked = await device.pick();
    if (picked === null) return;
    const focused = this.focused.get();
    const entry = focused === null ? undefined : this.entry(focused);
    const after = entry?.id ?? this.tail ?? null;
    const parent = entry?.parent ?? null;
    const upload = new Upload(this, picked, after, parent);
    this.previews.set(picked.token, picked.uri);
    this.#uploads.push(upload);
    this.#listed();
    void upload.store();
  }

  stored(upload: Upload): void {
    this.#uploads = this.#uploads.filter((candidate) => candidate !== upload);
    this.#listed();
  }
}
