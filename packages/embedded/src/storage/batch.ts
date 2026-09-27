import { EmbeddedInvariantError } from "../lib/error";
import type { DocAnswer, DocPage, DocRead, DocSurface, StoredDoc } from "./types";

interface Queued {
  read: DocRead;
  resolve: (answer: DocAnswer) => void;
  reject: (error: unknown) => void;
}

/**
 * The document and page reads issued within one turn, crossing into the store together. A
 * handler's concurrent reads (`Promise.all` of gets and index reads) reach the store before the
 * turn's microtasks drain, so they leave as one `doc.batch.read`, answered from one snapshot; a
 * turn's lone read takes its own call.
 */
export class Batch {
  private queued: Queued[] = [];

  constructor(private readonly surface: DocSurface) {}

  /** The read's answer; a failed read rejects alone. */
  read(read: DocRead): Promise<DocAnswer> {
    if (this.surface.batch === undefined) return this.one(read);
    return new Promise((resolve, reject) => {
      if (this.queued.length === 0) queueMicrotask(() => this.flush());
      this.queued.push({ read, resolve, reject });
    });
  }

  /** The document a `doc` read answered. */
  static doc(answer: DocAnswer): StoredDoc | undefined {
    if (answer.kind === "doc") return answer.doc;
    throw Batch.mismatch(answer);
  }

  /** The page a `page` read answered. */
  static page(answer: DocAnswer): DocPage {
    if (answer.kind === "page") return answer.page;
    throw Batch.mismatch(answer);
  }

  private flush(): void {
    const queued = this.queued;
    this.queued = [];
    const batch = this.surface.batch;
    if (queued.length === 1 || batch === undefined) {
      for (const entry of queued) this.one(entry.read).then(entry.resolve, entry.reject);
      return;
    }
    batch.read(queued.map((entry) => entry.read)).then(
      (answers) => {
        for (const [index, entry] of queued.entries()) {
          const answer = answers[index];
          if (answer === undefined)
            entry.reject(new EmbeddedInvariantError("document batch answered too few reads"));
          else if (answer.kind === "error") entry.reject(answer.error);
          else entry.resolve(answer);
        }
      },
      (error: unknown) => {
        for (const entry of queued) entry.reject(error);
      },
    );
  }

  private async one(read: DocRead): Promise<DocAnswer> {
    switch (read.kind) {
      case "doc":
        return { kind: "doc", doc: await this.surface.read(read.table, read.id) };
      case "page":
        return { kind: "page", page: await this.surface.page.read(read.spec) };
      case "version":
        return { kind: "version", version: await this.surface.version.read(read.table, read.id) };
    }
  }

  private static mismatch(answer: DocAnswer): Error {
    return answer.kind === "error"
      ? answer.error
      : new EmbeddedInvariantError(`document batch answered a ${answer.kind} read out of order`);
  }
}
