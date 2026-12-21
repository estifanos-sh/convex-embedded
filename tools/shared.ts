import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import {
  CALLED,
  CALLED_OTHER,
  FAILED,
  REFUSED,
  REFUSED_OTHER,
  UNSAID,
} from "../demos/notes/lib/sentences.ts";
import { PAGE } from "../demos/notes/lib/workspace.ts";
import { HEADER } from "./contract/contract.ts";

const SWIFT = "demos/notes/swift/Notes/Sentences.swift";
const KOTLIN = "demos/notes/android/src/main/kotlin/dev/convex/embedded/notes/Sentences.kt";
const SWIFT_LISTS = "demos/notes/swift/Notes/Lists.swift";
const KOTLIN_LISTS = "demos/notes/android/src/main/kotlin/dev/convex/embedded/notes/Lists.kt";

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
 * What the notes apps share from `demos/notes/lib` as the Swift and Android apps carry it: what a
 * typed code says (`sentences.ts`), so every platform says the same thing for the same code, and
 * the rows a list asks a page at a time (`workspace.ts`, `PAGE`), so every platform pages alike.
 */
export class Shared {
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
  static let calledOther = ${quoted(CALLED_OTHER)}
  static let called: [String: String] = [
${swiftLines(CALLED)}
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
    const val CALLED_OTHER = ${quoted(CALLED_OTHER)}
    val called: Map<String, String> = mapOf(
${kotlinLines(CALLED)}
    )
}
`;
    const swiftLists = `${HEADER}
/// The rows every list asks a page at a time (demos/notes/lib/workspace.ts, \`PAGE\`).
enum Lists {
  static let page = ${PAGE}.0
}
`;
    const kotlinLists = `${HEADER}
package dev.convex.embedded.notes

/** The rows every list asks a page at a time (demos/notes/lib/workspace.ts, \`PAGE\`). */
object Lists {
    const val PAGE = ${PAGE}.0
}
`;
    return new Map([
      [join(this.#root, SWIFT), swift],
      [join(this.#root, KOTLIN), kotlin],
      [join(this.#root, SWIFT_LISTS), swiftLists],
      [join(this.#root, KOTLIN_LISTS), kotlinLists],
    ]);
  }

  /** Writes each file that differs from the table, or with `check` fails; answers the paths written. */
  write(check: boolean): string[] {
    const written: string[] = [];
    for (const [path, text] of this.files) {
      if (existsSync(path) && readFileSync(path, "utf8") === text) continue;
      if (check) throw new Error(`${path} drifted from demos/notes/lib`);
      writeFileSync(path, text);
      written.push(path);
    }
    return written;
  }
}
