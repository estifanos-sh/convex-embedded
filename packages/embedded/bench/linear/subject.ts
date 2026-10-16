import type { GenericId } from "convex/values";

import type { Batch, Dataset, Issue } from "./data";
import type { Detail } from "./oracle";
import type { IoCount, Memory } from "./probe";

/**
 * What the field and file workloads run through a subject's own client: the replicated mutations
 * that grow a note's rich text and list and seed the cards, and the query that pages them, by name,
 * and the device actions that store and read a file.
 */
export interface Fields {
  mutation(
    name: "notes:create" | "notes:type" | "notes:append" | "cards:seed",
    args: Record<string, string | number>,
  ): Promise<unknown>;
  query(name: "cards:page", args: Record<string, string | number>): Promise<unknown>;
  fileStore(bytes: number): Promise<GenericId<"_storage">>;
  /** Reads the file `reads` times at once, inside one action. */
  fileGet(id: GenericId<"_storage">, reads: number): Promise<unknown>;
  fileUrl(id: GenericId<"_storage">): Promise<unknown>;
}

/**
 * How each write is acknowledged (SPEC.md, "Durability"): `strict` only once a persistence fence
 * covers it; `grouped` once its transaction commits, with one fence ending the run.
 */
export type Durability = "strict" | "grouped";

/** What a subject declares about itself, which the race checks before it measures anything. */
export interface Certificate {
  /** `product` and `engine` (labelled engine-level) rank; `oracle` and `diagnostic` never do. */
  readonly role: "product" | "engine" | "oracle" | "diagnostic";
  /** Where its engine runs: a worker, or the page's main thread. */
  readonly thread: "worker" | "main";
  /** Null when it can acknowledge each write only after a persistence fence; else why it cannot. */
  readonly strict: string | null;
  /** The persistence fence a strict write waits for, or a grouped run ends with. */
  readonly fence: string;
  /** What one stored issue is. */
  readonly rows: string;
  /** How its code reaches the page: the race's production build, or the dev server's graph. */
  readonly build: "production" | "dev";
}

/** Turns a subject's own answers into canonical rows, outside the timer. */
export interface Decoder {
  /** An answer listing issues (a list, a filter, a hydration, an assignee's issues). */
  issues(answer: unknown): (Issue | null)[];
  issue(answer: unknown): Issue | null;
  detail(answer: unknown): Detail;
}

/**
 * One store under comparison, driven through the same workloads. Positions index the dataset.
 * Every read answers the subject's own result, materialized as JavaScript values on the page.
 */
export interface Subject {
  readonly name: string;
  readonly certificate: Certificate;
  readonly decoder: Decoder;
  /** Where the subject runs the field and file workloads, when it holds collaborative fields. */
  readonly fields?: Fields;
  /** Opens the store; `strict` makes every later write wait for a persistence fence. */
  open(durability?: Durability): Promise<void>;
  /** Commits each of `batches`, in order, one transaction each, without a fence. */
  load(dataset: Dataset, batches: readonly Batch[]): Promise<void>;
  hydrate(): Promise<unknown>;
  list(team: string, state: string, limit: number): Promise<unknown>;
  byLabel(label: number, limit: number): Promise<unknown>;
  get(position: number): Promise<unknown>;
  detail(position: number): Promise<unknown>;
  /** An assignee's issues by `updatedAt`: read only to verify what writes moved. */
  assigned(assignee: string, limit: number): Promise<unknown>;
  update(position: number, priority: number, updatedAt: number): Promise<void>;
  /** Makes every write acknowledged so far durable. */
  fence(): Promise<void>;
  /** Closes the store durably: every acknowledged write survives a power cut once it returns. */
  close(): Promise<void>;
  /** The bytes the subject's files hold once closed, where it can name its files. */
  size(): Promise<number | undefined>;
  /** The IO since the last call, where the subject can count it. */
  io(): Promise<IoCount | undefined>;
  /** Its memory since the last `io`, where the subject can read it; reported, never gated. */
  memory(): Promise<Memory | undefined>;
  destroy(): Promise<void>;
}

/** The summed sizes of the named OPFS files; a file not there counts nothing. */
export async function opfsBytes(names: readonly string[]): Promise<number> {
  const root = await navigator.storage.getDirectory();
  let total = 0;
  for (const name of names) {
    try {
      total += (await (await root.getFileHandle(name)).getFile()).size;
    } catch {}
  }
  return total;
}
