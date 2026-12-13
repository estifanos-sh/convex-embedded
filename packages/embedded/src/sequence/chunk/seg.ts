import { Key, type Run, withinRun } from "./key";
import type { Router } from "./router";
import { countScalars, scalarUnit } from "./scalars";

export class Seg {
  constructor(
    public run: Run,
    public off: number,
    public len: number,
    public text: string,
  ) {}

  get key(): Key {
    return Key.char(this.run, this.off);
  }

  get end(): number {
    return this.off + this.len;
  }

  part(from: number, to: number): Seg {
    const a = scalarUnit(this.text, from);
    const b = scalarUnit(this.text, to);
    return new Seg(this.run, this.off + from, to - from, this.text.slice(a, b));
  }

  below(router: Router, key: Key): number {
    if (!withinRun(key, this.run)) return router.cmp(this.key, key) < 0 ? this.len : 0;
    const at = key.at(this.run.length);
    if (at?.kind !== "off") return 0;
    const most = key.length > this.run.length + 1 ? at.off : at.off - 1;
    return Math.min(Math.max(most - this.off + 1, 0), this.len);
  }
}

export function textSeg(run: Run, off: number, text: string): Seg {
  return new Seg(run, off, countScalars(text), text);
}
