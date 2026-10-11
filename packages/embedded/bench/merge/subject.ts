import type { Patch } from "./trace";

/** One engine holding one text document, as the race drives it. */
export interface Subject {
  readonly name: string;
  /** Whether applying a patch already encodes its update, so one replay measures both. */
  readonly encodes: boolean;
  /** Replace the document with an empty one. */
  reset(): void;
  /** Apply `patch` as its own transaction. */
  apply(patch: Patch): void;
  /** Apply `patch` as its own transaction and answer the bytes of its update. */
  update(patch: Patch): number;
  save(): Uint8Array;
  /** Replace the document with the one `saved` holds. */
  load(saved: Uint8Array): void;
  text(): string;
}
