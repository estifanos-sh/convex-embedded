/**
 * A text change as retained, inserted and deleted runs of scalars, composable: the deployment's
 * copy of a field's text is a base and composed deltas in levels (the component's copy), so a push
 * writes its change and a handler's read of the whole value reads a bounded number of documents.
 */
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Change } from "../op";

/** A text field's change at its root: an insertion or a deletion. */
export type Text = Extract<Change, { readonly kind: "insert" | "delete" }>;

export type Step =
  | { readonly kind: "retain"; readonly n: number }
  | { readonly kind: "delete"; readonly n: number }
  | { readonly kind: "insert"; readonly n: number; readonly text: string };

const HIGH = 0xd800;
const LOW = 0xdc00;

/** The UTF-16 index `n` scalars past `from` in `text`. */
export function advance(text: string, from: number, n: number): number {
  let at = from;
  for (let left = n; left > 0 && at < text.length; left--) {
    const code = text.charCodeAt(at);
    at += code >= HIGH && code < LOW && at + 1 < text.length ? 2 : 1;
  }
  return at;
}

/** The scalars in `text` between UTF-16 indexes `from` and `to`. */
export function scalars(text: string, from = 0, to = text.length): number {
  let count = to - from;
  for (let at = from + 1; at < to; at++) {
    const code = text.charCodeAt(at);
    const before = text.charCodeAt(at - 1);
    if (code >= LOW && code <= 0xdfff && before >= HIGH && before < LOW) count--;
  }
  return count;
}

/** The steps of a delta, read a piece at a time. */
class Cursor {
  #at = 0;
  #offset = 0;

  constructor(private readonly steps: readonly Step[]) {}

  peek(): Step | undefined {
    return this.steps[this.#at];
  }

  /** At most `n` scalars of the current step. */
  take(n: number): Step {
    const step = this.steps[this.#at];
    if (step === undefined) return { kind: "retain", n: 0 };
    const left = step.n - this.#offset;
    const k = Math.min(n, left);
    let piece: Step;
    if (step.kind === "insert") {
      const from = advance(step.text, 0, this.#offset);
      piece = { kind: "insert", n: k, text: step.text.slice(from, advance(step.text, from, k)) };
    } else piece = { kind: step.kind, n: k };
    if (k === left) {
      this.#at++;
      this.#offset = 0;
    } else this.#offset += k;
    return piece;
  }
}

export class Delta {
  readonly steps: Step[] = [];

  /** A canonical or authored change at its rank, as a delta. */
  static of(change: Text): Delta {
    const delta = new Delta();
    delta.push({ kind: "retain", n: change.rank });
    if (change.kind === "delete") delta.push({ kind: "delete", n: change.len });
    else delta.push({ kind: "insert", n: scalars(change.text), text: change.text });
    return delta;
  }

  /** Append `step`, merging it into the last and keeping an insertion before a deletion. */
  push(step: Step): void {
    if (step.n === 0) return;
    const last = this.steps.at(-1);
    if (step.kind === "insert" && last?.kind === "delete") {
      const before = this.steps.at(-2);
      if (before?.kind === "insert")
        this.steps[this.steps.length - 2] = {
          kind: "insert",
          n: before.n + step.n,
          text: before.text + step.text,
        };
      else this.steps.splice(this.steps.length - 1, 0, step);
      return;
    }
    if (last === undefined || last.kind !== step.kind) this.steps.push(step);
    else if (last.kind === "insert" && step.kind === "insert")
      this.steps[this.steps.length - 1] = {
        kind: "insert",
        n: last.n + step.n,
        text: last.text + step.text,
      };
    else if (last.kind !== "insert")
      this.steps[this.steps.length - 1] = { kind: last.kind, n: last.n + step.n };
  }

  /** This delta, then `after`. */
  compose(after: Delta): Delta {
    const out = new Delta();
    const mine = new Cursor(this.steps);
    for (const step of after.steps) {
      if (step.kind === "insert") {
        out.push(step);
        continue;
      }
      let n = step.n;
      while (n > 0) {
        const head = mine.peek();
        if (head === undefined) {
          out.push({ kind: step.kind, n });
          break;
        }
        if (head.kind === "delete") {
          out.push(mine.take(Number.POSITIVE_INFINITY));
          continue;
        }
        const piece = mine.take(n);
        if (step.kind === "retain") out.push(piece);
        else if (piece.kind === "retain") out.push({ kind: "delete", n: piece.n });
        n -= piece.n;
      }
    }
    while (mine.peek() !== undefined) out.push(mine.take(Number.POSITIVE_INFINITY));
    if (out.steps.at(-1)?.kind === "retain") out.steps.pop();
    return out;
  }

  apply(text: string): string {
    const parts: string[] = [];
    let at = 0;
    for (const step of this.steps) {
      if (step.kind === "insert") parts.push(step.text);
      else {
        const to = advance(text, at, step.n);
        if (step.kind === "retain") parts.push(text.slice(at, to));
        at = to;
      }
    }
    parts.push(text.slice(at));
    return parts.join("");
  }

  encode(): Uint8Array {
    return Bytes.encode((out) => {
      out.count(this.steps.length);
      for (const step of this.steps) {
        out.byte(step.kind === "retain" ? 0 : step.kind === "insert" ? 1 : 2);
        if (step.kind === "insert") out.str(step.text);
        else out.u64(BigInt(step.n));
      }
    });
  }

  static decode(bytes: Uint8Array): Delta {
    const reader = new Reader(bytes);
    const delta = new Delta();
    for (let count = reader.count(), at = 0; at < count; at++) {
      const tag = reader.tag(3);
      if (tag === 1) {
        const text = reader.str();
        delta.steps.push({ kind: "insert", n: scalars(text), text });
      } else delta.steps.push({ kind: tag === 0 ? "retain" : "delete", n: Number(reader.u64()) });
    }
    reader.finish();
    return delta;
  }
}
