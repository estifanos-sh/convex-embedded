// A spec file as TypeScript sees it through the content mapper (`mapper.ts`), and the citations
// of it in code comments. A spec file is a title and its rules, each named by an identifier: in
// Markdown each `##` heading is a rule's id and the text under it what the rule holds; in YAML each
// top-level key is a rule's id, holding its `rule`, the rules and principles it follows `from`
// (none: an axiom), the gate rows that exercise it (`checked`), the Lean declarations that model
// or prove it (`lean`: each a qualified name, `Embedded.RoomOrder.held_agree`) and the outside
// techniques it is built on (`source`: each `{ name, what, url }`, the url https), under a leading
// comment that is the file's title.
import { existsSync, readFileSync } from "node:fs";
import { basename, dirname, extname, relative, resolve } from "node:path";
import { isMap, isNode, isScalar, isSeq, parseDocument } from "yaml";
import { Machine } from "./machine.ts";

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

/** A rule a YAML rule follows from, as written: `Rule`, `<path>.Rule` or `principles.<Name>`. */
export interface Source {
  readonly name: string;
  readonly start: number;
}

/** An outside technique a YAML rule is built on: the system, what was taken, and its page. */
export interface Credit {
  readonly name: string;
  readonly what: string;
  readonly url: string;
}

export interface Rule {
  readonly id: string;
  readonly start: number;
  readonly doc: string;
  /** What a YAML rule follows from; `undefined` for a Markdown rule, which names none. */
  readonly from: readonly Source[] | undefined;
  readonly checked: readonly string[];
  /** The Lean declarations a YAML rule names, each qualified by its namespaces. */
  readonly lean: readonly string[];
  readonly source: readonly Credit[];
  /** The states, inputs and transitions a YAML rule declares (`machine.ts`), as written. */
  readonly machine: Machine | undefined;
}

// A citation names a spec file by its path, rooted (`docs/spec/sync/pages.yaml`) or, on a page of
// the spec, relative to `docs/spec` (`sync/pages.yaml`), and then any rules after commas (`, Held,
// Ack`). A rule may open the next line, after a comment's marker, and may sit in backticks, which
// clippy's `doc_markdown` asks of a compound id in a doc comment. A path is a whole
// token: a site page such as `docs/content/guide/client.md` is not one.
const CITATION =
  /(?<![\w/+.-])(docs\/(?:spec|engineering)\/)?([a-z]+(?:\/[a-z]+)*\.(?:md|yaml))`?((?:,(?: |\n[ \t]*(?:\/\/[/!]?|#)?[ \t]*)`?[A-Z][A-Za-z0-9]*\b`?)*)/g;
const CITED = /[A-Z][A-Za-z0-9]*/g;
const HEADING = /^(#{1,2})[ \t]+(.+?)[ \t]*$/;
const IDENTIFIER = /^[A-Z][A-Za-z0-9]*$/;
const SOURCE = /^(?:([a-z]+(?:\/[a-z]+)*)\.)?([A-Z][A-Za-z0-9]*)$/;
const FIELDS = new Set(["rule", "from", "checked", "lean", "source", "machine"]);
const CREDIT = new Set(["name", "what", "url"]);
const FENCE = /^```/;
const LEAN = /^[A-Za-z_][A-Za-z0-9_']*(?:\.[A-Za-z_][A-Za-z0-9_']*)+$/;

/** What is wrong with a skill's front matter: an agent loads the skill by it, or never does. */
export class Front {
  static decode(content: string): string[] {
    const block = /^---\n(.*?)\n---\n/s.exec(content)?.[1];
    if (block === undefined) return ["no front matter"];
    const document = parseDocument(block);
    const [error] = document.errors;
    if (error !== undefined) return [error.message.split("\n")[0] ?? ""];
    return ["name", "description"]
      .filter((key) => typeof document.get(key) !== "string")
      .map((key) => `no ${key}`);
  }
}

/** A spec file's rules and the problems met reading them: Markdown (`.md`) or YAML (`.yaml`). */
export abstract class Spec {
  readonly rules: Rule[] = [];
  readonly problems: Problem[] = [];
  /** A YAML file's title, its leading comment, named for the file; a Markdown title is a rule. */
  protected title: Rule | undefined;

  static decode(fileName: string, content: string): Spec {
    return extname(fileName) === ".yaml"
      ? new Yaml(content, Citations.title(fileName))
      : new Markdown(content);
  }

  /** The module TypeScript reads for the file at `fileName`, under the repository's `root`. */
  map(fileName: string, root: string): Mapped {
    let text = "";
    const mappings: Segment[] = [];
    const named = new Set<string>();
    for (const rule of this.title === undefined ? this.rules : [this.title, ...this.rules]) {
      if (!IDENTIFIER.test(rule.id) || named.has(rule.id)) continue;
      named.add(rule.id);
      const from = rule.from?.length
        ? `\n\nFrom: ${rule.from.map(({ name }) => name).join(", ")}.`
        : "";
      const lean = rule.lean.length ? `\n\nLean: ${rule.lean.join(", ")}.` : "";
      const source = rule.source
        .map(({ name, what, url }) => `\n\nSource: [${name}](${url}), ${what}.`)
        .join("");
      text += `/**\n${(rule.doc + from + lean + source).replaceAll("*/", "*\\/")}\n */\nexport declare const `;
      mappings.push(
        rule === this.title
          ? [text.length, rule.id.length, rule.start, 0, 1]
          : [text.length, rule.id.length, rule.start, rule.id.length, 0],
      );
      text += `${rule.id}: unique symbol;\n`;
    }
    let index = 0;
    for (const rule of this.rules) {
      for (const source of rule.from ?? []) {
        const [path, id] = Sources.split(source.name);
        const file =
          path === undefined ? undefined : (Sources.file(root, path) ?? `docs/spec/${path}.yaml`);
        text += "export type { ";
        const at = source.start + source.name.length - id.length;
        mappings.push([text.length, id.length, at, id.length, 0]);
        text += `${id} as _${index++} }`;
        text +=
          file === undefined
            ? ";\n"
            : ` from ${JSON.stringify(Sources.specifier(fileName, resolve(root, file)))};\n`;
      }
    }
    return { text, mappings, diagnostics: this.problems };
  }

  protected problem(messageText: string, start: number, length: number, code: number): void {
    this.problems.push({ messageText, start, length, code });
  }
}

class Markdown extends Spec {
  constructor(content: string) {
    super();
    let offset = 0;
    let fenced = false;
    let open: { id: string; start: number; lines: string[] } | undefined;
    const close = () => {
      if (open !== undefined) {
        this.rules.push({
          id: open.id,
          start: open.start,
          doc: open.lines.join("\n").trim(),
          from: undefined,
          checked: [],
          lean: [],
          source: [],
          machine: undefined,
        });
      }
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
        this.problem(
          `A spec heading is a rule's id, an identifier such as 'CatchUp': '${id}' is not one.`,
          start,
          id.length,
          1,
        );
      } else if (this.rules.some((rule) => rule.id === id)) {
        this.problem(`The rule '${id}' is named twice.`, start, id.length, 2);
      }
    }
    close();
  }
}

class Yaml extends Spec {
  constructor(content: string, title: string) {
    super();
    const document = parseDocument(content, {
      version: "1.2",
      schema: "core",
      uniqueKeys: true,
      prettyErrors: false,
    });
    for (const error of [...document.errors, ...document.warnings]) {
      const [start, end] = error.pos;
      this.problem(error.message, start, end - start, 3);
    }
    const comment = document.commentBefore?.trim() ?? "";
    if (comment === "") {
      this.problem(
        "A spec file opens with a comment that is its title, then a blank line.",
        0,
        0,
        4,
      );
    }
    this.title = {
      id: title,
      start: content.indexOf("#") + 1,
      doc: comment.replaceAll(/^ ?/gm, ""),
      from: undefined,
      checked: [],
      lean: [],
      source: [],
      machine: undefined,
    };
    const root = document.contents;
    if (!isMap(root)) {
      this.problem("A spec file is a map of rules.", 0, 0, 5);
      return;
    }
    for (const pair of root.items) {
      const key = pair.key;
      if (!isScalar(key) || typeof key.value !== "string" || !IDENTIFIER.test(key.value)) {
        const [start, end] = Yaml.range(key);
        this.problem("A rule's id is an identifier such as 'CatchUp'.", start, end - start, 1);
        continue;
      }
      const id = key.value;
      const [start] = Yaml.range(key);
      if (id === title || this.rules.some((rule) => rule.id === id)) {
        this.problem(`The rule '${id}' is named twice, or as its file.`, start, id.length, 2);
      }
      const value = pair.value;
      if (!isMap(value)) {
        this.problem(
          `The rule '${id}' is a map of 'rule', 'from' and 'checked'.`,
          start,
          id.length,
          6,
        );
        continue;
      }
      let doc: string | undefined;
      let from: Source[] | undefined;
      const checked: string[] = [];
      const lean: string[] = [];
      const source: Credit[] = [];
      let machine: Machine | undefined;
      for (const field of value.items) {
        const name = isScalar(field.key) ? field.key.value : undefined;
        const [at, end] = Yaml.range(field.key);
        if (typeof name !== "string" || !FIELDS.has(name)) {
          this.problem(
            `A rule holds only 'rule', 'from', 'checked', 'lean', 'source' and 'machine'.`,
            at,
            end - at,
            7,
          );
        } else if (name === "machine") {
          machine = Machine.decode(field.value, (text, start, length) =>
            this.problem(text, start, length, 14),
          );
        } else if (name === "source") {
          const credits = Yaml.credits(field.value);
          if (credits === undefined) {
            this.problem(
              "'source' is a list of { name, what, url }, each text and the url https.",
              at,
              end - at,
              12,
            );
          } else {
            source.push(...credits);
          }
        } else if (name === "rule") {
          if (isScalar(field.value) && typeof field.value.value === "string") {
            doc = field.value.value.trim();
          }
        } else {
          const items = Yaml.strings(field.value);
          if (items === undefined) {
            this.problem(`'${name}' is a list of names.`, at, end - at, 8);
          } else if (name === "checked") {
            checked.push(...items.map(({ name }) => name));
          } else if (name === "lean") {
            for (const item of items) {
              if (LEAN.test(item.name)) lean.push(item.name);
              else {
                this.problem(
                  `'${item.name}' names no Lean declaration: a qualified name such as 'Embedded.RoomOrder.held_agree'.`,
                  item.start,
                  item.name.length,
                  13,
                );
              }
            }
          } else {
            from = items;
            for (const source of items) {
              if (!SOURCE.test(source.name)) {
                this.problem(
                  `'${source.name}' names no rule: 'Rule', '<path>.Rule' or 'principles.<Name>'.`,
                  source.start,
                  source.name.length,
                  9,
                );
              }
            }
          }
        }
      }
      if (doc === undefined || doc === "") {
        this.problem(`The rule '${id}' states nothing: its 'rule' is text.`, start, id.length, 10);
      }
      if (from === undefined) {
        this.problem(
          `The rule '${id}' names what it follows 'from' ([] for an axiom).`,
          start,
          id.length,
          11,
        );
      }
      this.rules.push({
        id,
        start,
        doc: doc ?? "",
        from: from ?? [],
        checked,
        lean,
        source,
        machine,
      });
    }
    this.machines();
  }

  /**
   * Check each machine that names only machines of this file; one that names another file's is
   * checked by `tools/citations.ts`, which reads every file.
   */
  private machines(): void {
    const local = new Map<string, Machine>();
    for (const rule of this.rules) if (rule.machine !== undefined) local.set(rule.id, rule.machine);
    for (const [id, machine] of local) {
      const named = [
        ...machine.include.map(({ name }) => name),
        ...[...machine.states, ...machine.inputs].flatMap(({ holds }) =>
          holds.map(({ type }) => type),
        ),
      ];
      if (named.some((name) => name.includes("."))) continue;
      const included: Machine[] = [];
      for (const name of machine.include) {
        const found = local.get(name.name);
        if (found === undefined || name.name === id) {
          this.problem(
            `'${name.name}' names no other machine of this file.`,
            name.start,
            name.name.length,
            14,
          );
        } else included.push(found.merge([]));
      }
      machine.merge(included).check(
        (text, start, length) => this.problem(text, start, length, 14),
        (name) => local.has(name),
      );
    }
  }

  private static range(node: unknown): [number, number] {
    const range = isNode(node) ? node.range : undefined;
    return range === undefined || range === null ? [0, 0] : [range[0], range[1]];
  }

  private static credits(node: unknown): Credit[] | undefined {
    if (!isSeq(node)) return undefined;
    const found: Credit[] = [];
    for (const item of node.items) {
      if (!isMap(item)) return undefined;
      const fields = new Map<string, string>();
      for (const pair of item.items) {
        const key = isScalar(pair.key) ? pair.key.value : undefined;
        const value = isScalar(pair.value) ? pair.value.value : undefined;
        if (typeof key !== "string" || !CREDIT.has(key) || typeof value !== "string") {
          return undefined;
        }
        fields.set(key, value.trim());
      }
      const name = fields.get("name");
      const what = fields.get("what");
      const url = fields.get("url");
      if (!name || !what || url === undefined || !URL.canParse(url)) return undefined;
      if (new URL(url).protocol !== "https:") return undefined;
      found.push({ name, what, url });
    }
    return found;
  }

  private static strings(node: unknown): Source[] | undefined {
    if (!isSeq(node)) return undefined;
    const found: Source[] = [];
    for (const item of node.items) {
      if (!isScalar(item) || typeof item.value !== "string") return undefined;
      found.push({ name: item.value, start: Yaml.range(item)[0] });
    }
    return found;
  }
}

/** Where a YAML rule's `from` names point. */
export class Sources {
  /** `sync/pages.Held` as its file's path under `docs/spec` and the rule: `["sync/pages", "Held"]`. */
  static split(name: string): [string | undefined, string] {
    const match = SOURCE.exec(name);
    return [match?.[1], match?.[2] ?? name];
  }

  /** The file under `root` a path names (`docs/spec/<path>.yaml`, else `.md`), or `undefined`. */
  static file(root: string, path: string): string | undefined {
    for (const extension of [".yaml", ".md"]) {
      const file = `docs/spec/${path}${extension}`;
      if (existsSync(resolve(root, file))) return file;
    }
    return undefined;
  }

  static specifier(fileName: string, target: string): string {
    const path = relative(dirname(fileName), target);
    return path.startsWith(".") ? path : `./${path}`;
  }
}

export interface Citation {
  /** The cited file under `docs/`: `spec/sync/pages.yaml`. */
  readonly file: string;
  readonly rule: string | undefined;
  readonly start: number;
  readonly length: number;
}

/**
 * The citations a text makes of the spec and the engineering rules: `docs/spec/<topic>/<file>.yaml,
 * <Rule>` cites a rule, and the path alone the file, whose title is its id. On a page of the spec
 * (`relative`), a path may leave out `docs/spec/`.
 */
export class Citations {
  readonly found: Citation[] = [];
  /** Each citation's whole text, its path and rules, as `[start, end]`. */
  readonly spans: Array<[number, number]> = [];

  constructor(content: string, relative = false) {
    for (const match of content.matchAll(CITATION)) {
      const [whole, rooted, path = "", rules = ""] = match;
      if (rooted === undefined && !relative) continue;
      this.spans.push([match.index, match.index + whole.length]);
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
      text += "export type { ";
      mappings.push([
        text.length,
        id.length,
        cited.start,
        cited.length,
        cited.rule === undefined ? 1 : 0,
      ]);
      text += `${id} as _${index} } from ${JSON.stringify(Sources.specifier(fileName, resolve(root, `docs/${cited.file}`)))};\n`;
    }
    return { text: text === "" ? "export {};\n" : text, mappings, diagnostics: [] };
  }

  static title(file: string): string {
    const name = basename(file, extname(file));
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
    if (spec === undefined) return `cites docs/${cited.file}, which does not exist`;
    if (cited.rule === undefined || spec.rules.some(({ id }) => id === cited.rule)) {
      return undefined;
    }
    return `cites \`${cited.rule}\`, which docs/${cited.file} does not hold`;
  }

  /** Where a machine `name` written in `file` points: `Name` there, `<path>.Name` under `docs/spec`. */
  locate(file: string, name: string): { file: string; rule: string } {
    const [path, rule] = Sources.split(name);
    if (path === undefined) return { file, rule };
    return {
      file: (Sources.file(this.root, path) ?? `docs/spec/${path}.yaml`).slice("docs/".length),
      rule,
    };
  }

  /**
   * The machine the rule `rule` of `file` declares, every machine it includes taken in, or
   * `undefined` when it declares none or an include names none or includes itself.
   */
  machine(file: string, rule: string, through: readonly string[] = []): Machine | undefined {
    const key = `${file}#${rule}`;
    const machine = this.spec(file)?.rules.find(({ id }) => id === rule)?.machine;
    if (machine === undefined || through.includes(key)) return undefined;
    const included: Machine[] = [];
    for (const name of machine.include) {
      const at = this.locate(file, name.name);
      const found = this.machine(at.file, at.rule, [...through, key]);
      if (found === undefined) return undefined;
      included.push(found);
    }
    return machine.merge(included);
  }

  /** The file under `docs/` (`spec/sync/pages.yaml`) read, or `undefined` when there is none. */
  spec(file: string): Spec | undefined {
    if (!this.read.has(file)) {
      const path = resolve(this.root, `docs/${file}`);
      this.read.set(
        file,
        existsSync(path) ? Spec.decode(path, readFileSync(path, "utf8")) : undefined,
      );
    }
    return this.read.get(file);
  }
}
