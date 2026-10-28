import type { BlockNoteEditor } from "@blocknote/core";

import { api } from "../../../convex/_generated/api";
import type { Id } from "../../../convex/_generated/dataModel";
import { Pages } from "../../../lib/pages";

import type { BlockKept, BlockSaved, BlockWrite } from "../../../convex/documents";

import { blocksOf, idsOf, writesOf, writesOfRows, type BlockRow } from "./blocks";
import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

/** Where the body's writes stand, for the save indicator. */
export type EditorStatus = {
  lifecycle: "ready" | "closed";
  /** A write is waiting for its pause. */
  queued: boolean;
  /** A write is committed locally and not yet known synced. */
  draft: boolean;
  error: { code?: string; message: string } | null;
};

const PAGE = 64;
const PAUSE_MS = 150;

type Editor = BlockNoteEditor;

/** What the body reads and writes through: the embedded client of any platform. */
export type BodyClient = Pick<ConvexEmbeddedClient, "watchQuery" | "mutation">;

/**
 * A document's body bound to one editor: its blocks are rows read a page at a time and ordered
 * by the document's and each block's list of child ids; the editor's changes are written back by
 * `documents.saveBody`, whose patches the engine diffs into merges, so two writers' edits join.
 * A block the editor made is named by the row its first write inserted from then on.
 */
export class Body {
  #status: EditorStatus = { lifecycle: "ready", queued: false, draft: false, error: null };
  readonly #listeners = new Set<() => void>();
  /** The row each block the editor made was written as. */
  readonly #rows = new Map<string, string>();
  /** The rows the editor last showed: a row it no longer shows was removed by it. */
  #shown = new Set<string>();
  #order: string[] | undefined;
  /** Each row and the top order as the editor last read or wrote them: what a write changes. */
  #base = new Map<string, BlockWrite>();
  #baseOrder: string[] = [];
  #blocks: Map<string, BlockRow> | undefined;
  #applying = false;
  #pending = false;
  /** A write is running: the rows lag the editor until it lands. */
  #writing = false;
  #timer: ReturnType<typeof setTimeout> | undefined;
  /** The error shown came from a read, which the next answer of the reads replaces. */
  #readFailed = false;
  /**
   * The last write was refused (a document the device does not hold yet): the editor's changes
   * are still to be written, again once the reads next answer.
   */
  #saveFailed = false;
  #saving: Promise<void> = Promise.resolve();
  readonly #stops: (() => void)[] = [];
  #loaded!: () => void;
  /** Settles once the editor shows the rows the body first read. */
  readonly ready = new Promise<void>((resolve) => {
    this.#loaded = resolve;
  });

  constructor(
    private readonly client: BodyClient,
    private readonly editor: Editor,
    private readonly documentId: Id<"documents">,
  ) {}

  get status(): EditorStatus {
    return this.#status;
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  open(): void {
    const outline = this.client.watchQuery(api.documents.outline, { id: this.documentId });
    const readOutline = () => {
      try {
        const order = outline.localQueryResult();
        if (order === undefined) return;
        this.#order = order;
        this.#read();
        this.#remote();
      } catch (error) {
        this.#fail(error, true);
      }
    };
    this.#stops.push(outline.onUpdate(readOutline));
    readOutline();
    const pages = new Pages<BlockRow>(
      (paginationOpts) =>
        this.client.watchQuery(api.documents.blocks, { id: this.documentId, paginationOpts }),
      PAGE,
      (row) => row._id,
    );
    const readPages = () => {
      const { results, status, error } = pages.snapshot;
      if (error !== undefined) return this.#fail(error, true);
      if (status === "CanLoadMore") {
        pages.loadMore();
        return;
      }
      if (status === "Exhausted") {
        this.#blocks = new Map(results.map((row) => [row._id, row]));
        this.#read();
        this.#remote();
      }
    };
    this.#stops.push(pages.subscribe(readPages));
    this.#stops.push(this.editor.onChange(() => this.#changed()));
  }

  /** Settles once every write already started has landed; a write still waiting starts none. */
  get idle(): Promise<void> {
    return this.#saving;
  }

  /** Waits for every change the editor made to be written. */
  async flush(): Promise<void> {
    if (this.#timer !== undefined) {
      clearTimeout(this.#timer);
      this.#timer = undefined;
      this.#saving = this.#saving.then(() => this.#save());
    }
    await this.#saving;
  }

  async close(): Promise<void> {
    await this.flush();
    for (const stop of this.#stops.splice(0)) stop();
    this.#set({ lifecycle: "closed" });
  }

  /**
   * The row a block names: the row it was written as, or its own id when it is a row the body read
   * or showed. A row the body showed stays named so after another writer removes it, so a save
   * names it and lays only the editor's own edit where it stood.
   */
  #row = (id: string): string | undefined =>
    this.#rows.get(id) ?? (this.#shown.has(id) || this.#blocks?.has(id) === true ? id : undefined);

  #changed(): void {
    if (this.#applying) return;
    this.#pending = true;
    this.#set({ queued: true });
    if (this.#timer !== undefined) clearTimeout(this.#timer);
    this.#timer = setTimeout(() => {
      this.#timer = undefined;
      this.#saving = this.#saving.then(() => this.#save());
    }, PAUSE_MS);
  }

  async #save(): Promise<void> {
    this.#pending = false;
    this.#writing = true;
    const document = this.editor.document;
    const blocks = this.#based(this.#writes(document));
    const showing = new Set(idsOf(document).flatMap((id) => this.#row(id) ?? []));
    const removed = [...this.#shown].filter((id) => !showing.has(id));
    try {
      const created = await this.client.mutation(api.documents.saveBody, {
        id: this.documentId,
        blocks,
        base: this.#baseOrder as Id<"blocks">[],
        removed: removed as Id<"blocks">[],
      });
      for (const [made, row] of Object.entries(created)) this.#rows.set(made, row);
      // The base is what this write saved: typing that landed while it ran is the next write's.
      this.#remember(this.#writes(document));
      // An inserted row holds only its text: the marks and children the editor shows are owed.
      for (const row of Object.values(created)) {
        const base = this.#base.get(row);
        if (base === undefined) continue;
        this.#base.set(row, { ...base, content: { ...base.content, marks: [] }, children: [] });
      }
      this.#shown = new Set([...showing, ...Object.values(created)]);
      this.#readFailed = false;
      this.#set({ queued: this.#pending, draft: true, error: null });
      // A new block's marks and children are written by the next write, once its row exists. Only
      // a block that has them owes one: a write owing nothing must not follow itself, or a row
      // the deployment refuses would be inserted again by every write after it.
      if (Object.keys(created).length > 0 && owed(blocks)) this.#changed();
    } catch (error) {
      this.#fail(error);
    } finally {
      this.#writing = false;
      // Every watch this write changed answered before it resolved, so the rows held are current.
      this.#remote();
    }
  }

  /** The rows as the editor should show them, applied when no change of its own is waiting. */
  #remote(): void {
    if (this.#order === undefined || this.#blocks === undefined) return;
    if (this.#pending || this.#writing || this.#timer !== undefined) return;
    const rows = this.#blocks;
    const target = blocksOf(this.#order, rows);
    const current = this.#writes(this.editor.document);
    const wanted = writesOfRows(this.#order, rows);
    // A block the editor made keeps its own key once its row exists: the rows show what the
    // editor shows when everything but the keys agrees, and the editor is left as it is.
    if (JSON.stringify(unkeyed(current)) === JSON.stringify(unkeyed(wanted))) {
      this.#remember(wanted);
      this.#set({ draft: false });
      this.#loaded();
      return;
    }
    this.#remember(wanted);
    const cursor = this.#cursor();
    this.#applying = true;
    try {
      this.editor.replaceBlocks(
        this.editor.document,
        // The editor always ends in an empty paragraph, as one a user types into does: a caret
        // placed below the last block lands in it, never in a block's frame, where a typed space
        // is whitespace the browser drops. `#writes` leaves it out of every write.
        [...target, { type: "paragraph", content: "" }],
      );
      this.#rows.clear();
      this.#shown = new Set(idsOf(this.editor.document).filter((id) => rows.has(id)));
      if (cursor !== undefined && this.editor.getBlock(cursor) !== undefined)
        this.editor.setTextCursorPosition(cursor, "end");
    } finally {
      this.#applying = false;
    }
    this.#set({ draft: false });
    this.#loaded();
  }

  /** The editor's blocks as rows, without the empty paragraph that ends it unless it is a row. */
  #writes(document: Editor["document"]): BlockWrite[] {
    const writes = writesOf(document, this.#row);
    const last = writes.at(-1);
    const trailing =
      last !== undefined &&
      last.id === undefined &&
      last.type === "paragraph" &&
      last.content.text === "" &&
      last.children.length === 0;
    return trailing ? writes.slice(0, -1) : writes;
  }

  /**
   * Each written row marked with what the editor last read of it; a row the editor left as it
   * read it, with every block under it, travels as its id alone.
   */
  #based(blocks: readonly BlockWrite[]): (BlockSaved | BlockKept)[] {
    return blocks.map((block) => {
      const id = block.id;
      const base = id === undefined ? undefined : this.#base.get(id);
      const children = this.#based(block.children);
      if (id === undefined || base === undefined) return { ...block, children };
      const content = JSON.stringify(own(block)) !== JSON.stringify(own(base));
      const read = base.children.flatMap((child) => (child.id === undefined ? [] : [child.id]));
      const kept =
        read.length === children.length &&
        children.every((child, at) => !("key" in child) && child.id === read[at]);
      if (!content && kept) return { id };
      return {
        ...block,
        base: {
          content,
          // The text the editor last showed: the save lays only the editor's own edit since then
          // onto the row, so a removal another writer made is not typed back from a stale view.
          text: base.content.text,
          children: read,
        },
        children,
      };
    });
  }

  /** The editor's state as the rows now hold it: the base of its next write. */
  #remember(blocks: readonly BlockWrite[]): void {
    this.#base.clear();
    this.#baseOrder = blocks.flatMap(({ id }) => (id === undefined ? [] : [id]));
    const pending = [...blocks];
    for (let block = pending.pop(); block !== undefined; block = pending.pop()) {
      if (block.id !== undefined) this.#base.set(block.id, block);
      pending.push(...block.children);
    }
  }

  #cursor(): string | undefined {
    try {
      const id = this.editor.getTextCursorPosition().block.id;
      return this.#row(id) ?? id;
    } catch {
      return undefined;
    }
  }

  /**
   * A read answered: an error an earlier read left is no longer so, and a write the reads were
   * not ready for is made again.
   */
  #read(): void {
    if (this.#saveFailed) {
      this.#saveFailed = false;
      this.#changed();
    }
    if (!this.#readFailed) return;
    this.#readFailed = false;
    this.#set({ error: null });
  }

  #fail(error: unknown, read = false): void {
    this.#readFailed = read;
    if (!read) this.#saveFailed = true;
    this.#set({
      error: { message: error instanceof Error ? error.message : String(error) },
      queued: false,
    });
  }

  #set(next: Partial<EditorStatus>): void {
    const status = { ...this.#status, ...next };
    // A status that did not change is not news: a store that always answers a new object makes
    // a subscribed view render forever.
    if (JSON.stringify(status) === JSON.stringify(this.#status)) return;
    this.#status = status;
    for (const listener of this.#listeners) listener();
  }
}

/** A block's own fields, without its identity, base or children. */
function own({ type, props, content, table }: BlockWrite): unknown {
  return { type, props, content, table };
}

/** Whether a new block among `blocks` holds marks or children its inserting write left out. */
function owed(blocks: readonly (BlockSaved | BlockKept)[]): boolean {
  return blocks.some(
    (block) =>
      "key" in block &&
      ((block.id === undefined && (block.content.marks.length > 0 || block.children.length > 0)) ||
        owed(block.children)),
  );
}

/** The writes without the editor's keys, which only name blocks to the editor. */
function unkeyed(blocks: readonly BlockWrite[]): unknown[] {
  return blocks.map(({ key: _key, children, ...block }) => ({
    ...block,
    children: unkeyed(children),
  }));
}
