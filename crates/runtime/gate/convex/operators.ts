// Equality, relational comparison, lexical assignment and Array slicing over the values whose
// fast paths the engine inlines, answered as Convex's V8 answers them.
import { query } from "./lib.ts";

const operands: unknown[] = [
  0,
  -0,
  1,
  1.5,
  Number.NaN,
  2 ** 31,
  "1",
  "a",
  "a".repeat(40),
  null,
  undefined,
  true,
  1n,
  Symbol.iterator,
  {},
  [1],
];

const pairs = (compare: (a: unknown, b: unknown) => boolean): string =>
  operands.map((a) => operands.map((b) => (compare(a, b) ? "1" : "0")).join("")).join(" ");

export const equality = query(() => {
  const rope = "a".repeat(20) + "a".repeat(20);
  return [
    pairs((a, b) => a === b),
    pairs((a, b) => a !== b),
    pairs((a, b) => a == b),
    pairs((a, b) => a != b),
    [operands[8] === rope, operands[8] == rope, operands[14] == operands[15]],
  ];
});

export const relational = query(() => {
  const numbers = [0, -0, 1, 1.5, -2.5, 2 ** 31, Number.NaN, Infinity, -Infinity];
  const compares = [
    (a: number, b: number) => a < b,
    (a: number, b: number) => a <= b,
    (a: number, b: number) => a > b,
    (a: number, b: number) => a >= b,
  ];
  return compares.map((compare) =>
    numbers.map((a) => numbers.map((b) => (compare(a, b) ? "1" : "0")).join("")).join(" "),
  );
});

export const lexicalAssignment = query(() => {
  const answers: unknown[] = [];
  let total = 0;
  for (let i = 0; i < 4; i += 1) answers.push((total = total + i));
  answers.push(total);
  for (const step of [0, 1]) {
    try {
      switch (step) {
        case 0:
          // @ts-expect-error: the assignment runs inside the declaration's dead zone on purpose
          answers.push((late = 1) + 1);
        case 1:
          let late = 2;
          answers.push((late = late + 1));
      }
    } catch (error) {
      answers.push(error instanceof Error ? `${error.name}: ${error.message}` : String(error));
    }
  }
  return answers;
});

export const sliceAndSplice = query(() => {
  class Tagged extends Array<number> {}
  const list = [0, 1, 2, 3, 4, 5];
  const holes: number[] = [];
  holes[0] = 1;
  holes[2] = 3;
  const grown = [0, 1, 2];
  const shrunk = [0, 1, 2, 3, 4];
  const frozen = [1, 2, 3];
  Object.freeze(frozen);
  const fixed = [1, 2, 3];
  Object.defineProperty(fixed, "length", { writable: false });
  const tagged = Tagged.from([1, 2, 3]);
  const like = { length: 3, 0: "a", 2: "c" };
  const attempt = (run: () => unknown) => {
    try {
      return run();
    } catch (error) {
      return error instanceof Error ? `${error.name}: ${error.message}` : String(error);
    }
  };
  const inherited = (index: number, run: () => unknown) => {
    Reflect.set(Object.prototype, index, "P");
    try {
      return run();
    } finally {
      Reflect.deleteProperty(Object.prototype, index);
    }
  };
  return [
    inherited(3, () => {
      const short = [1, 2, 3];
      short.length = 5;
      const removed = short.splice(0, 1);
      return [removed, Object.getOwnPropertyNames(short), short.join()];
    }),
    inherited(7, () => {
      const shrinking = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9];
      const count = {
        valueOf() {
          shrinking.length = 6;
          return 1;
        },
      };
      const removed: unknown = Reflect.apply(Array.prototype.splice, shrinking, [1, count]);
      return [removed, Object.getOwnPropertyNames(shrinking), shrinking.join()];
    }),
    list.slice(),
    list.slice(2),
    list.slice(-2),
    list.slice(1, -1),
    list.slice(4, 2),
    list.slice(Number.NaN, 2.7),
    holes.slice(0, 3).length,
    1 in holes.slice(),
    tagged.slice(1) instanceof Tagged,
    Array.prototype.slice.call(like, 0),
    grown.splice(1, 1, 7, 8, 9),
    grown,
    shrunk.splice(1, 3, 6),
    shrunk,
    [0, 1, 2].splice(1),
    [0, 1, 2].splice(-1, 0, 5),
    tagged.splice(0, 1) instanceof Tagged,
    attempt(() => frozen.splice(0, 1)),
    attempt(() => fixed.splice(0, 1)),
    fixed,
    attempt(() => Array.prototype.splice.call(like, 1, 1, "b", "d")),
    like,
  ];
});
