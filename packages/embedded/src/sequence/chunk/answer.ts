import { type Logged, Row, readOps, writeOps } from "./op";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { nameTable } from "./codec";
import type { Tie } from "./tie";
import { type Entry, Router } from "./router";

export class Answer {
  constructor(
    readonly logged: readonly Logged[],
    readonly router: readonly Entry[],
  ) {}

  encode(own: Tie): Uint8Array {
    const out = new Bytes();
    out.count(this.logged.length);
    const names = nameTable(Row.OWN, own);
    for (const logged of this.logged) {
      out.i64(logged.counter);
      writeOps(out, logged.ops, names);
    }
    new Router(this.router).write(out);
    return out.finish();
  }

  static decode(this: void, bytes: Uint8Array, own: Tie): Answer {
    const reader = new Reader(bytes);
    const n = reader.count();
    const logged: Logged[] = [];
    const names = nameTable(Row.OWN, own);
    for (let at = 0; at < n; at++) {
      const counter = reader.i64();
      logged.push({ counter, ops: readOps(reader, names) });
    }
    const router = Router.read(reader).entries;
    reader.finish();
    return new Answer(logged, router);
  }
}
