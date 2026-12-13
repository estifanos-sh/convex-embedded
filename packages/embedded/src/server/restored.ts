import { record } from "../lib/record";
import { Veiled } from "./veiled";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";

/** {@link Patch} */
export class Restored {
  readonly #held = new Set<string>();

  constructor(
    current: Record<string, unknown>,
    private readonly collaborative: ReadonlySet<string>,
  ) {
    for (const field of collaborative) Restored.#scan(current[field], this.#held);
  }

  // docs/spec/mutations/revisions.yaml, History
  fields(saved: Record<string, unknown>): Record<string, unknown> {
    return Object.fromEntries(
      [...this.collaborative]
        .filter((field) => field in saved)
        .map((field) => [field, Restored.#named(saved[field], this.#held)]),
    );
  }

  static #scan(value: unknown, held: Set<string>): void {
    if (Array.isArray(value)) {
      for (const item of value) Restored.#scan(item, held);
      return;
    }
    const entries = record(value);
    if (entries === undefined) return;
    for (const [key, entry] of Object.entries(entries)) {
      if (key === "_id" && typeof entry === "string") held.add(entry);
      else Restored.#scan(entry, held);
    }
  }

  static #named(value: unknown, held: ReadonlySet<string>): unknown {
    if (Veiled.decode(value) !== undefined) return value;
    if (Array.isArray(value)) return value.map((item) => Restored.#named(item, held));
    const entries = record(value);
    if (entries === undefined) return value;
    return Object.fromEntries(
      Object.entries(entries)
        .filter(([key, entry]) => key !== "_id" || (typeof entry === "string" && held.has(entry)))
        .map(([key, entry]) => [key, Restored.#named(entry, held)]),
    );
  }
}
