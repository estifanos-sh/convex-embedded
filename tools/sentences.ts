import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { FAILED, REFUSED, REFUSED_OTHER, UNSAID } from "../demos/notes/lib/sentences.ts";
import { HEADER } from "./contract/contract.ts";

const SWIFT = "demos/notes/swift/Notes/Sentences.swift";
const KOTLIN = "demos/notes/android/src/main/kotlin/dev/convex/embedded/notes/Sentences.kt";

const quoted = (text: string): string => JSON.stringify(text);

const swiftLines = (table: Readonly<Record<string, string>>): string =>
  Object.entries(table)
    .map(([code, text]) => `    ${quoted(code)}: ${quoted(text)},`)
    .join("\n");

const kotlinLines = (table: Readonly<Record<string, string>>): string =>
  Object.entries(table)
    .map(([code, text]) => `        ${quoted(code)} to ${quoted(text)},`)
    .join("\n");

/**
 * `demos/notes/lib/sentences.ts` as the Swift and Android apps carry it, so every platform says the
 * same thing for the same code.
 */
export class Sentences {
  readonly #root: string;

  constructor(root: string) {
    this.#root = root;
  }

  get files(): ReadonlyMap<string, string> {
    const swift = `${HEADER}
/// What a typed code says (demos/notes/lib/sentences.ts).
enum Sentences {
  static let unsaid = ${quoted(UNSAID)}
  static let failed: [String: String] = [
${swiftLines(FAILED)}
  ]
  static let refusedOther = ${quoted(REFUSED_OTHER)}
  static let refused: [String: String] = [
${swiftLines(REFUSED)}
  ]
}
`;
    const kotlin = `${HEADER}
package dev.convex.embedded.notes

/** What a typed code says (demos/notes/lib/sentences.ts). */
object Sentences {
    const val UNSAID = ${quoted(UNSAID)}
    val failed: Map<String, String> = mapOf(
${kotlinLines(FAILED)}
    )
    const val REFUSED_OTHER = ${quoted(REFUSED_OTHER)}
    val refused: Map<String, String> = mapOf(
${kotlinLines(REFUSED)}
    )
}
`;
    return new Map([
      [join(this.#root, SWIFT), swift],
      [join(this.#root, KOTLIN), kotlin],
    ]);
  }

  /** Writes each file that differs from the table, or with `check` fails; answers the paths written. */
  write(check: boolean): string[] {
    const written: string[] = [];
    for (const [path, text] of this.files) {
      if (existsSync(path) && readFileSync(path, "utf8") === text) continue;
      if (check) throw new Error(`${path} drifted from demos/notes/lib/sentences.ts`);
      writeFileSync(path, text);
      written.push(path);
    }
    return written;
  }
}
