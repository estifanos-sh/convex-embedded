import { appendFileSync } from "node:fs";

type Json = Record<string, unknown>;

export class WireTrace {
  readonly #path: string;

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
    }
    appendFileSync(this.#path, `${JSON.stringify(out)}\n`);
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
