import { record } from "../lib/record";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";

/** {@link Patch} */
export class Restored {
  // docs/spec/mutations/revisions.yaml, History
  static fields(
    saved: Record<string, unknown>,
    current: Record<string, unknown>,
    collaborative: ReadonlySet<string>,
  ): Record<string, unknown> {
    const held = new Set<string>();
    for (const field of collaborative) Restored.#held(current[field], held);
    return Object.fromEntries(
      [...collaborative]
        .filter((field) => field in saved)
        .map((field) => [field, Restored.#named(saved[field], held)]),
    );
  }

  static #held(value: unknown, held: Set<string>): void {
    if (Array.isArray(value)) {
      for (const item of value) Restored.#held(item, held);
      return;
    }
    const entries = record(value);
    if (entries === undefined) return;
    for (const [key, entry] of Object.entries(entries)) {
      if (key === "_id" && typeof entry === "string") held.add(entry);
      else Restored.#held(entry, held);
    }
  }

  static #named(value: unknown, held: ReadonlySet<string>): unknown {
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
