// A spec file as TypeScript sees it through the content mapper (`mapper.ts`), and the citations
// of it in code comments. A spec file is a title and its rules: each `##` heading is a rule's id,
// an identifier, and the text under it is what the rule holds.
import { existsSync, readFileSync } from "node:fs";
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

// A citation names a spec file by its path, rooted (`docs/spec/sync/pages.md`) or, on a page of the
// spec, relative to `docs/spec` (`sync/pages.md`), and then any rules after commas (`, Held, Ack`).
// A rule may open the next line, after a comment's marker, and may sit in backticks, which clippy's
// `doc_markdown` asks of a compound id in a doc comment. A path is a whole token: no `+page.md`.
const CITATION =
  /(?<![\w/+.-])(docs\/(?:spec|engineering)\/)?([a-z]+(?:\/[a-z]+)*)\.md`?((?:,(?: |\n[ \t]*(?:\/\/[/!]?|#)?[ \t]*)`?[A-Z][A-Za-z0-9]*\b`?)*)/g;
const CITED = /[A-Z][A-Za-z0-9]*/g;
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
  /** The cited file under `docs/`, without its extension: `spec/sync/pages`. */
  readonly file: string;
  readonly rule: string | undefined;
  readonly start: number;
  readonly length: number;
}

/**
 * The citations a text makes of the spec and the engineering rules: `docs/spec/<topic>/<file>.md,
 * <Rule>` cites a rule, and the path alone the file, whose title is its id. On a page of the spec
 * (`relative`), a path may leave out `docs/spec/`.
 */
export class Citations {
  readonly found: Citation[] = [];

  constructor(content: string, relative = false) {
    for (const match of content.matchAll(CITATION)) {
      const [whole, rooted, path = "", rules = ""] = match;
      if (rooted === undefined && !relative) continue;
      const file = `${rooted === undefined ? "spec/" : rooted.slice("docs/".length)}${path}`;
      const after = match.index + whole.length - rules.length;
      const named = [...rules.matchAll(CITED)];
      if (named.length === 0) {
        this.found.push({ file, rule: undefined, start: match.index, length: whole.length });
      }
      for (const rule of named) {
        this.found.push({ file, rule: rule[0], start: after + rule.index, length: rule[0].length });
      }
    }
  }

  map(fileName: string, root: string): Mapped {
    let text = "";
    const mappings: Segment[] = [];
    for (const [index, cited] of this.found.entries()) {
      const id = cited.rule ?? Citations.title(cited.file);
      const path = relative(dirname(fileName), resolve(root, `docs/${cited.file}.md`));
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

/** The spec and engineering files under a root, each read once, that citations are checked against. */
export class Library {
  private readonly read = new Map<string, Spec | undefined>();
  private readonly root: string;

  constructor(root: string) {
    this.root = root;
  }

  /** Why a citation names nothing, or `undefined` when its file holds it. */
  check(cited: Citation): string | undefined {
    const spec = this.spec(cited.file);
    if (spec === undefined) return `cites docs/${cited.file}.md, which does not exist`;
    if (cited.rule === undefined || spec.rules.some(({ id }) => id === cited.rule)) {
      return undefined;
    }
    return `cites \`${cited.rule}\`, which docs/${cited.file}.md does not hold`;
  }

  private spec(file: string): Spec | undefined {
    if (!this.read.has(file)) {
      const path = resolve(this.root, `docs/${file}.md`);
      this.read.set(file, existsSync(path) ? new Spec(readFileSync(path, "utf8")) : undefined);
    }
    return this.read.get(file);
  }
}
