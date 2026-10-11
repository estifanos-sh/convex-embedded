/**
 * One engine on one trace, in a worker of its own so the page can measure what the document holds
 * and drop all of it after: `open` loads the engine, `replay` applies every patch and keeps the
 * document, `finish` saves, loads, and replays again encoding each update.
 */
import { AutomergeSubject } from "./automerge";
import { DiamondSubject } from "./diamond";
import { LoroSubject } from "./loro";
import { OursSubject } from "./ours";
import { WalkerSubject } from "./walker";
import type { Subject } from "./subject";
import type { Trace } from "./trace";
import { YjsSubject } from "./yjs";

export type Request =
  | { readonly op: "open"; readonly engine: string; readonly trace: Trace }
  | { readonly op: "replay" }
  | { readonly op: "finish" };

export type Answer =
  | { readonly op: "opened" }
  | { readonly op: "replayed"; readonly applyMs: number }
  | {
      readonly op: "finished";
      /** The subject's text in characters, which a concurrent trace's walker need not share with
       * the trace's recorded end. */
      readonly chars: number;
      /** Whether that text is the recorded end, for a concurrent trace. */
      readonly end?: boolean;
      readonly updateMs: number;
      readonly updateBytes: number;
      readonly saveMs: number;
      readonly saveBytes: number;
      readonly loadMs: number;
    }
  | { readonly op: "failed"; readonly error: string };

async function opened(engine: string): Promise<Subject> {
  switch (engine) {
    case "ours":
      return OursSubject.open();
    case "diamond-types":
      return DiamondSubject.open();
    case "loro":
      return LoroSubject.open();
    case "yjs":
      return YjsSubject.open();
    case "automerge":
      return AutomergeSubject.open();
    case "walker":
      return WalkerSubject.open();
    default:
      throw new Error(`unknown engine ${engine}`);
  }
}

function checked(held: Subject, trace: Trace, at: string): void {
  if (held.text() !== trace.end)
    throw new Error(`${held.name} on ${trace.name}: the text after ${at} is not the trace's`);
}

/** The engine this worker races, and what its first replay measured. */
class Replay {
  private held: { subject: Subject; trace: Trace } | undefined;
  private encoded = 0;
  private applyMs = 0;

  async answer(request: Request): Promise<Answer> {
    if (request.op === "open") {
      this.held = { subject: await opened(request.engine), trace: request.trace };
      return { op: "opened" };
    }
    if (this.held === undefined) throw new Error("no engine is open");
    const { subject, trace } = this.held;
    if (request.op === "replay" && trace.txns !== undefined && subject instanceof WalkerSubject) {
      const started = performance.now();
      subject.reset();
      subject.sequence(trace.txns);
      this.applyMs = performance.now() - started;
      return { op: "replayed", applyMs: this.applyMs };
    }
    if (request.op === "replay") {
      const started = performance.now();
      subject.reset();
      this.encoded = 0;
      if (subject.encodes) for (const patch of trace.patches) this.encoded += subject.update(patch);
      else for (const patch of trace.patches) subject.apply(patch);
      this.applyMs = performance.now() - started;
      checked(subject, trace, "its replay");
      return { op: "replayed", applyMs: this.applyMs };
    }
    return this.finish(subject, trace);
  }

  private finish(subject: Subject, trace: Trace): Answer {
    if (trace.txns !== undefined && subject instanceof WalkerSubject) {
      // A concurrent trace loads from its log: the replay of every event from nothing must reach
      // the text sequencing reached.
      const text = subject.text();
      const started = performance.now();
      const loaded = subject.checkout();
      const loadMs = performance.now() - started;
      if (loaded !== text)
        throw new Error(`walker on ${trace.name}: its load parts from its replay`);
      return {
        op: "finished",
        chars: Array.from(text).length,
        end: text === trace.end,
        updateMs: this.applyMs,
        updateBytes: 0,
        saveMs: 0,
        saveBytes: encoder.encode(text).length,
        loadMs,
      };
    }
    let started = performance.now();
    const saved = subject.save();
    const saveMs = performance.now() - started;
    subject.reset();
    started = performance.now();
    subject.load(saved);
    subject.text();
    const loadMs = performance.now() - started;
    checked(subject, trace, "its load");
    let updateMs = this.applyMs;
    let updateBytes = this.encoded;
    if (!subject.encodes) {
      subject.reset();
      updateBytes = 0;
      started = performance.now();
      for (const patch of trace.patches) updateBytes += subject.update(patch);
      updateMs = performance.now() - started;
      checked(subject, trace, "its update replay");
    }
    return {
      op: "finished",
      chars: Array.from(subject.text()).length,
      updateMs,
      updateBytes,
      saveMs,
      saveBytes: saved.byteLength,
      loadMs,
    };
  }
}

const encoder = new TextEncoder();
const replay = new Replay();
self.addEventListener("message", (event: MessageEvent<Request>) => {
  replay.answer(event.data).then(
    (reply) => self.postMessage(reply),
    (error: unknown) => self.postMessage({ op: "failed", error: String(error) }),
  );
});
