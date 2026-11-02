import { EmbeddedInvariantError } from "../../lib/error";
import type { Members } from "./rope";

const QUOTE = 0x22;
const BACKSLASH = 0x5c;
const COMMA = 0x2c;
const COLON = 0x3a;
const OPEN_ARRAY = 0x5b;
const CLOSE_ARRAY = 0x5d;
const OPEN_OBJECT = 0x7b;
const CLOSE_OBJECT = 0x7d;

/** A rendered JSON string's members, found by scanning it, in UTF-16 units. */
export class Scanned implements Members {
  /** The last comma found in each container, which a later, higher index resumes from. */
  readonly #marks = new Map<number, { readonly index: number; readonly at: number }>();

  constructor(private readonly json: string) {}

  count(): Promise<number> {
    return Promise.resolve(this.json.length);
  }

  member(
    container: number,
    _level: number,
    index: number,
  ): Promise<{ readonly at: number; readonly end: boolean }> {
    if (index === 0) {
      const next = this.json.charCodeAt(container + 1);
      return Promise.resolve({
        at: container + 1,
        end: next === CLOSE_ARRAY || next === CLOSE_OBJECT,
      });
    }
    const mark = this.#marks.get(container);
    const resume = mark !== undefined && mark.index <= index ? mark : undefined;
    if (resume?.index === index) return Promise.resolve({ at: resume.at, end: false });
    let depth = 0;
    let quoted = false;
    let commas = resume?.index ?? 0;
    for (let at = resume?.at ?? container + 1; at < this.json.length; at++) {
      const char = this.json.charCodeAt(at);
      if (quoted) {
        if (char === BACKSLASH) at++;
        else if (char === QUOTE) quoted = false;
      } else if (char === QUOTE) quoted = true;
      else if (char === OPEN_ARRAY || char === OPEN_OBJECT) depth++;
      else if (char === CLOSE_ARRAY || char === CLOSE_OBJECT) {
        if (depth === 0) return Promise.resolve({ at, end: true });
        depth--;
      } else if (char === COMMA && depth === 0 && ++commas === index) {
        this.#marks.set(container, { index, at: at + 1 });
        return Promise.resolve({ at: at + 1, end: false });
      }
    }
    throw Scanned.#open();
  }

  async valued(container: number, level: number, index: number): Promise<number> {
    const { at } = await this.member(container, level, index);
    if (this.json.charCodeAt(container) !== OPEN_OBJECT) return at;
    let quoted = false;
    for (let past = at; past < this.json.length; past++) {
      const char = this.json.charCodeAt(past);
      if (quoted) {
        if (char === BACKSLASH) past++;
        else if (char === QUOTE) quoted = false;
      } else if (char === QUOTE) quoted = true;
      else if (char === COLON) return past + 1;
    }
    throw Scanned.#open();
  }

  keyed(container: number): boolean {
    return this.json.charCodeAt(container) === OPEN_OBJECT;
  }

  async key(container: number, level: number, index: number): Promise<string | undefined> {
    if (!this.keyed(container)) return undefined;
    const { at } = await this.member(container, level, index);
    for (let past = at + 1; past < this.json.length; past++) {
      const char = this.json.charCodeAt(past);
      if (char === BACKSLASH) past++;
      else if (char === QUOTE) {
        const key: unknown = JSON.parse(this.json.slice(at, past + 1));
        if (typeof key === "string") return key;
        break;
      }
    }
    throw Scanned.#open();
  }

  closing(at: number, _level: number): Promise<number> {
    let depth = 0;
    let quoted = false;
    for (let past = at; past < this.json.length; past++) {
      const char = this.json.charCodeAt(past);
      if (quoted) {
        if (char === BACKSLASH) past++;
        else if (char === QUOTE) quoted = false;
      } else if (char === QUOTE) quoted = true;
      else if (char === OPEN_ARRAY || char === OPEN_OBJECT) depth++;
      else if (char === CLOSE_ARRAY || char === CLOSE_OBJECT) {
        if (depth === 0) return Promise.resolve(past);
        depth--;
      } else if (char === COMMA && depth === 0) return Promise.resolve(past);
    }
    throw Scanned.#open();
  }

  static #open(this: void): EmbeddedInvariantError {
    return new EmbeddedInvariantError("sequencer: a rendered container that does not close");
  }
}
