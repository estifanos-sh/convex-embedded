/**
 * The slice of `bun:test` this lane uses.
 *
 * @remarks
 * `bun-types` is not a dependency of this package — the Bun lane is the only thing in the repository
 * that runs under Bun, and pulling a whole runtime's type surface in to type one test file would
 * put a second set of global declarations in front of every other lane. Replace this with
 * `bun-types` if Bun ever becomes a first-class target for the package source itself.
 */
declare module "bun:test" {
  interface Matchers<Actual> {
    toBe(expected: Actual): void;
    toEqual(expected: unknown): void;
    toThrow(expected?: RegExp | string): void;
    readonly rejects: {
      toThrow(expected?: RegExp | string): Promise<void>;
    };
  }

  export function afterAll(hook: () => Promise<void> | void): void;
  export function describe(name: string, body: () => void): void;
  export function expect<Actual>(actual: Actual): Matchers<Actual>;
  export function test(name: string, body: () => Promise<void> | void): void;
}
