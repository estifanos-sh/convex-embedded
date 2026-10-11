import type { GenericId } from "convex/values";

import type { Dataset } from "./data";
import type { IoCount, Memory } from "./probe";

/**
 * What the field and file workloads run through a subject's own client: the replicated mutations
 * that grow a note's rich text and list, by name, and the device actions that store and read a file.
 */
export interface Fields {
  mutation(
    name: "notes:create" | "notes:type" | "notes:append",
    args: Record<string, string | number>,
  ): Promise<unknown>;
  fileStore(bytes: number): Promise<GenericId<"_storage">>;
  /** Reads the file `reads` times at once, inside one action. */
  fileGet(id: GenericId<"_storage">, reads: number): Promise<unknown>;
  fileUrl(id: GenericId<"_storage">): Promise<unknown>;
}

/** One store under comparison, driven through the same workloads. Positions index the dataset. */
export interface Subject {
  readonly name: string;
  /** Where the subject runs the field and file workloads, when it holds collaborative fields. */
  readonly fields?: Fields;
  open(): Promise<void>;
  load(dataset: Dataset, batch: number): Promise<void>;
  hydrate(): Promise<number>;
  list(team: string, state: string, limit: number): Promise<number>;
  byLabel(label: number, limit: number): Promise<number>;
  get(position: number): Promise<void>;
  detail(position: number): Promise<void>;
  update(position: number, priority: number, updatedAt: number): Promise<void>;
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
