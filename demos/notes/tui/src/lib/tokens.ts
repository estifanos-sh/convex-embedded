import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";

import type { TokenStorage } from "@convex-dev/auth/react";

/**
 * Convex Auth's session on this machine: one JSON file its owner alone reads (mode 0600), written
 * whole to a copy and renamed into place, so it is the last session or the one before, never part
 * of one. A file that is absent or unreadable holds no session.
 */
export class FileTokens implements TokenStorage {
  readonly #held: Map<string, string>;

  constructor(private readonly path: string) {
    this.#held = FileTokens.#read(path);
  }

  getItem(key: string): string | null {
    return this.#held.get(key) ?? null;
  }

  setItem(key: string, value: string): void {
    this.#held.set(key, value);
    this.#write();
  }

  removeItem(key: string): void {
    if (this.#held.delete(key)) this.#write();
  }

  #write(): void {
    mkdirSync(dirname(this.path), { recursive: true });
    const apart = `${this.path}.writing`;
    writeFileSync(apart, JSON.stringify(Object.fromEntries(this.#held)), { mode: 0o600 });
    renameSync(apart, this.path);
  }

  static #read(path: string): Map<string, string> {
    let text: string;
    try {
      text = readFileSync(path, "utf8");
    } catch {
      return new Map();
    }
    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch {
      return new Map();
    }
    if (typeof parsed !== "object" || parsed === null) return new Map();
    return new Map(
      Object.entries(parsed).flatMap(([key, value]) =>
        typeof value === "string" ? [[key, value] as const] : [],
      ),
    );
  }
}
