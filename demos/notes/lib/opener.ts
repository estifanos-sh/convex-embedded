import type { FunctionReturnType, PaginationResult } from "convex/server";

import type { api } from "../convex/_generated/api.ts";
import type { Props } from "./kinds.ts";
import type { Rich } from "./rich.ts";
import { body } from "./workspace.ts";

type Read = FunctionReturnType<typeof api.pages.blocks>["page"][number];

/** A block row as the editor reads it, its text and props opened, or locked where this device cannot open them (`body`). */
export type Row = Omit<Read, "content" | "props"> & { content: Rich; props: Props };

/**
 * A page of blocks as `Pages` reads it, each block opened: an answer whose page is the one read
 * before keeps its opened rows, so an unchanged page stays the same array.
 */
export class Opener {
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
    const opened = { ...read, page: read.page.map((row: Read) => ({ ...row, ...body(row) })) };
    this.#cached = { read, opened };
    return opened;
  }
}
