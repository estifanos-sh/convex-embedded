import { convexToJson } from "convex/values";

/** Convex's value walk over any input, which checks its input at runtime as it walks. */
interface Walk {
  check(value: unknown): unknown;
}

const VALUES: Walk = { check: convexToJson };

/**
 * Convex's error for `value` when it is no Convex value, in `convexToJson`'s words, or `undefined`
 * when it is one. Only a refused write asks: the engine refuses an unencodable argument in words
 * of its own, and Convex's ctx refuses it before the syscall, in these.
 */
export function refusal(value: unknown): Error | undefined {
  try {
    VALUES.check(value);
    return undefined;
  } catch (error) {
    return error instanceof Error ? error : undefined;
  }
}

/** `write()`, refused as Convex refuses it when the engine cannot encode `value`. */
export function checked<T>(value: unknown, write: () => T): T {
  try {
    return write();
  } catch (error) {
    throw refusal(value) ?? error;
  }
}
