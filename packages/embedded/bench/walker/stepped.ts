/**
 * The elements a piece of engine work steps over: every copy the engine makes goes through an
 * array's or a map's iterator (a spread, `new Map`) or an array's `slice`, which the count wraps for
 * the work alone.
 */
export class Stepped {
  static count(this: void, work: () => void): number {
    const arrays = Array.prototype[Symbol.iterator];
    const maps = Map.prototype[Symbol.iterator];
    const slice = Array.prototype.slice;
    let stepped = 0;
    function* counted<T>(inner: Iterator<T>): Generator<T, void, undefined> {
      for (let next = inner.next(); next.done !== true; next = inner.next()) {
        stepped += 1;
        yield next.value;
      }
    }
    Array.prototype[Symbol.iterator] = function (this: unknown[]) {
      return counted(arrays.call(this));
    } as typeof arrays;
    Map.prototype[Symbol.iterator] = function (this: Map<unknown, unknown>) {
      return counted(maps.call(this));
    } as typeof maps;
    Array.prototype.slice = function (this: unknown[], start?: number, end?: number) {
      const out = slice.call(this, start, end);
      stepped += out.length;
      return out;
    };
    try {
      work();
    } finally {
      Array.prototype[Symbol.iterator] = arrays;
      Map.prototype[Symbol.iterator] = maps;
      Array.prototype.slice = slice;
    }
    return stepped;
  }
}
