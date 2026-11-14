import { Fragment, type Mark } from "../../src/component/sequenced/fragment";

export class Visits {
  runs = 0;
  marks = 0;
  groups = 0;
  owners = 0;
  readonly #restore: (() => void)[] = [];

  constructor() {
    const { width, moved, load } = Fragment;
    const { render } = Fragment.prototype;
    Fragment.width = (run, knows) => {
      this.runs += 1;
      return width(run, knows);
    };
    Fragment.moved = (run, before, after, marked) => {
      this.runs += 1;
      return moved(run, before, after, marked);
    };
    Fragment.load = (bodies) => {
      this.groups += 1;
      return load(bodies);
    };
    const read = (held: readonly Mark[], all: readonly Mark[]): readonly Mark[] => {
      this.marks += held.length;
      const owners = new Set(all.map(({ key, writer }) => JSON.stringify([key, writer])));
      this.owners = Math.max(this.owners, owners.size);
      return held;
    };
    Fragment.prototype.render = function (this: Fragment, known, from, to, marks) {
      return render.call(this, known, from, to, (at) => {
        const all = this.runs[at]?.marks ?? [];
        return read([...(marks?.(at) ?? all)], all);
      });
    };
    this.#restore.push(() => {
      Fragment.width = width;
      Fragment.moved = moved;
      Fragment.load = load;
      Fragment.prototype.render = render;
    });
  }

  close(): void {
    for (const undo of this.#restore.splice(0)) undo();
  }
}
