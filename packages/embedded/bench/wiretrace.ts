import { appendFileSync } from "node:fs";

type Json = Record<string, unknown>;

export class WireTrace {
  readonly #path: string;
  readonly #carried = { sent: new Set<number>(), received: new Set<number>() };

  constructor(prefix: string, device: number) {
    this.#path = `${prefix}.d${device}.jsonl`;
  }

  sent(text: string): void {
    this.#line("sent", text);
  }

  received(text: string): void {
    this.#line("received", text);
  }

  #line(dir: string, text: string): void {
    const frame = WireTrace.#parse(text);
    if (frame === undefined) return;
    const out: Json = { t: Date.now() / 1000, dir, type: frame.type, bytes: text.length };
    out.at = performance.timeOrigin + performance.now();
    const marks = this.#marks(text, dir === "sent" ? this.#carried.sent : this.#carried.received);
    if (marks.length > 0) out.marks = marks;
    if (frame.type === "ModifyQuerySet" || frame.type === "Transition") {
      const mods = Array.isArray(frame.modifications) ? frame.modifications : [];
      out.mods = mods.map((mod: unknown) => WireTrace.#mod(mod));
      if (frame.type === "Transition") out.ts = WireTrace.#parse(frame.endVersion)?.ts;
    } else if (frame.type === "Mutation") {
      const args = Array.isArray(frame.args) ? WireTrace.#parse(frame.args[0]) : undefined;
      const request = WireTrace.#parse(args?.request);
      out.id = frame.requestId;
      out.path = frame.udfPath;
      out.kind = request?.kind;
      out.records = Array.isArray(request?.records) ? request.records.length : undefined;
    } else if (frame.type === "MutationResponse") {
      out.id = frame.requestId;
      out.success = frame.success;
      out.ts = frame.ts;
      const answers = WireTrace.#parse(frame.result)?.answers;
      out.answers = Array.isArray(answers) ? answers.length : undefined;
      if (Array.isArray(answers)) out.parts = WireTrace.#parts(answers);
    }
    appendFileSync(this.#path, `${JSON.stringify(out)}\n`);
  }

  #marks(text: string, carried: Set<number>): [number, string][] {
    const found: [number, string][] = [];
    const take = (scanned: string, via: string) => {
      for (const ch of scanned) {
        const code = ch.codePointAt(0) ?? 0;
        const typed = code >= 0x10000 ? code - 0x10000 : code;
        if (typed < 0x4e00 || typed > 0x9fff || carried.has(typed)) continue;
        carried.add(typed);
        found.push([typed, via]);
      }
    };
    for (const [, b64] of text.matchAll(/\\?"\$bytes\\?":\\?"([A-Za-z0-9+/=]*)/g))
      take(Buffer.from(b64 ?? "", "base64").toString("utf8"), "bytes");
    take(text, "text");
    return found;
  }

  static #mod(mod: unknown): Json {
    const held = WireTrace.#parse(mod) ?? {};
    const out: Json = { type: held.type, q: held.queryId };
    if (held.type === "Add") {
      out.path = held.udfPath;
      const args = Array.isArray(held.args) ? WireTrace.#parse(held.args[0]) : undefined;
      const request = WireTrace.#parse(args?.request);
      if (request !== undefined) {
        out.kind = request.kind;
        out.query = request.query ?? request.functionName ?? request.name;
        out.owed = request.owed;
        out.since = request.since === undefined ? undefined : JSON.stringify(request.since);
        const known = WireTrace.#parse(request.known)?.$bytes;
        out.known = typeof known === "string" ? known.length : undefined;
        out.rows = Array.isArray(request.rows) ? request.rows.length : undefined;
        if (Array.isArray(request.follows))
          out.follows = request.follows.map((entry: unknown) => {
            const follow = WireTrace.#parse(entry) ?? {};
            return {
              field: String(follow.field).slice(-6),
              cursor: follow.cursor === null ? null : JSON.stringify(follow.cursor),
              own: follow.own === undefined ? undefined : true,
              behind: follow.behind,
              upTo: follow.upTo === undefined ? undefined : JSON.stringify(follow.upTo),
            };
          });
      }
    } else if (held.type === "QueryUpdated") {
      const value = WireTrace.#parse(held.value);
      out.bytes = JSON.stringify(held.value ?? null).length;
      if (value !== undefined) {
        out.keys = Object.keys(value);
        if (Array.isArray(value.tails))
          out.tails = value.tails.map((entry: unknown) => {
            const tail = WireTrace.#parse(entry) ?? {};
            const inner = WireTrace.#parse(tail.tail) ?? tail;
            return {
              field: String(tail.field).slice(-6),
              rows: Array.isArray(inner.rows) ? inner.rows.length : undefined,
              more: inner.more,
              shown: inner.shown,
              keys: Object.keys(inner),
            };
          });
        if (Array.isArray(value.rows)) out.rows = value.rows.length;
        if (Array.isArray(value.owed)) out.owedLeft = value.owed.length;
      }
    } else if (held.type === "QueryFailed") {
      out.error = String(held.errorMessage).slice(0, 120);
    }
    return out;
  }

  /** The bytes each key of the answers spells, and each key of the objects an array key holds. */
  static #parts(answers: readonly unknown[]): Json {
    const parts: Record<string, number> = {};
    const add = (key: string, value: unknown) => {
      parts[key] = (parts[key] ?? 0) + JSON.stringify(value ?? null).length;
    };
    for (const answer of answers) {
      const held = WireTrace.#parse(answer) ?? {};
      for (const [key, value] of Object.entries(held)) {
        add(key, value);
        if (!Array.isArray(value)) continue;
        for (const item of value) {
          const entry = WireTrace.#parse(item);
          if (entry !== undefined)
            for (const [inner, part] of Object.entries(entry)) add(`${key}.${inner}`, part);
        }
      }
    }
    return parts;
  }

  static #parse(value: unknown): Json | undefined {
    try {
      const parsed: unknown = typeof value === "string" ? JSON.parse(value) : value;
      return typeof parsed === "object" && parsed !== null && !Array.isArray(parsed)
        ? (parsed as Json)
        : undefined;
    } catch {
      return undefined;
    }
  }
}
