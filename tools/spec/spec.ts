// A spec file as TypeScript sees it through the content mapper (`mapper.ts`), and the citations
// of it in code comments. A spec file is a title and its rules: each `##` heading is a rule's id,
// an identifier, and the text under it is what the rule holds.
import { dirname, relative, resolve } from "node:path";

/** `[virtualStart, virtualLength, start, length, kind]`: kind 0 is verbatim, 1 an atom. */
export type Segment = [number, number, number, number, 0 | 1];

export interface Problem {
  readonly messageText: string;
  readonly start: number;
  readonly length: number;
  readonly code: number;
}

export interface Mapped {
  readonly text: string;
  readonly mappings: Segment[];
  readonly diagnostics: Problem[];
}

export interface Rule {
  readonly id: string;
  readonly start: number;
  readonly doc: string;
}

// A rule after the path's comma may open the comment's next line, and may sit in backticks, which
// clippy's `doc_markdown` asks of a compound id in a doc comment.
const CITATION =
  /docs\/spec\/([a-z]+(?:\/[a-z]+)*)\.md(?:,(?: |\n[ \t]*\/\/[/!]?[ \t]*)`?([A-Z][A-Za-z0-9]*)\b)?/g;
const HEADING = /^(#{1,2})[ \t]+(.+?)[ \t]*$/;
const IDENTIFIER = /^[A-Z][A-Za-z0-9]*$/;
const FENCE = /^```/;

export class Spec {
  readonly rules: Rule[] = [];
  readonly problems: Problem[] = [];

  constructor(content: string) {
    let offset = 0;
    let fenced = false;
    let open: { id: string; start: number; lines: string[] } | undefined;
    const close = () => {
      if (open !== undefined) this.rules.push({ ...open, doc: open.lines.join("\n").trim() });
    };
    for (const line of content.split("\n")) {
      const at = offset;
      offset += line.length + 1;
      if (FENCE.test(line)) fenced = !fenced;
      const heading = fenced ? null : HEADING.exec(line);
      if (heading === null) {
        open?.lines.push(line);
        continue;
      }
      close();
      const id = heading[2] ?? "";
      const start = at + line.indexOf(id, (heading[1] ?? "").length);
      open = { id, start, lines: [] };
      if (!IDENTIFIER.test(id)) {
        this.problems.push({
          messageText: `A spec heading is a rule's id, an identifier such as 'CatchUp': '${id}' is not one.`,
          start,
          length: id.length,
          code: 1,
        });
      } else if (this.rules.some((rule) => rule.id === id)) {
        this.problems.push({
          messageText: `The rule '${id}' is named twice.`,
          start,
          length: id.length,
          code: 2,
        });
      }
    }
    close();
  }

  map(): Mapped {
    let text = "";
    const mappings: Segment[] = [];
    const named = new Set<string>();
    for (const rule of this.rules) {
      if (!IDENTIFIER.test(rule.id) || named.has(rule.id)) continue;
      named.add(rule.id);
      text += `/**\n${rule.doc.replaceAll("*/", "*\\/")}\n */\nexport declare const `;
      mappings.push([text.length, rule.id.length, rule.start, rule.id.length, 0]);
      text += `${rule.id}: unique symbol;\n`;
    }
    return { text, mappings, diagnostics: this.problems };
  }
}

export interface Citation {
  readonly file: string;
  readonly rule: string | undefined;
  readonly start: number;
  readonly length: number;
}

/**
 * The citations a `//` comment makes of the spec: `docs/spec/<topic>/<file>.md, <Rule>` cites a
 * rule, and the path alone the file, whose title is its id.
 */
export class Citations {
  readonly found: Citation[] = [];

  constructor(content: string) {
    for (const match of content.matchAll(CITATION)) {
      const opens = content.lastIndexOf("\n", match.index) + 1;
      if (!content.slice(opens, match.index).includes("//")) continue;
      const file = match[1] ?? "";
      const rule = match[2];
      const end = match.index + match[0].length;
      this.found.push(
        rule === undefined
          ? { file, rule, start: match.index, length: match[0].length }
          : { file, rule, start: end - rule.length, length: rule.length },
      );
    }
  }

  map(fileName: string, root: string): Mapped {
    let text = "";
    const mappings: Segment[] = [];
    for (const [index, cited] of this.found.entries()) {
      const id = cited.rule ?? Citations.title(cited.file);
      const path = relative(dirname(fileName), resolve(root, `docs/spec/${cited.file}.md`));
      text += "export type { ";
      mappings.push([
        text.length,
        id.length,
        cited.start,
        cited.length,
        cited.rule === undefined ? 1 : 0,
      ]);
      text += `${id} as _${index} } from ${JSON.stringify(path.startsWith(".") ? path : `./${path}`)};\n`;
    }
    return { text: text === "" ? "export {};\n" : text, mappings, diagnostics: [] };
  }

  static title(file: string): string {
    const name = file.slice(file.lastIndexOf("/") + 1);
    return name.charAt(0).toUpperCase() + name.slice(1);
  }
}
