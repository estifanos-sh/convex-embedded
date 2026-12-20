import { ConvexError } from "convex/values";

// A page's place among its siblings is a key that sorts between its neighbours' (fractional
// indexing): an integer part whose head letter gives its length, so keys appended or prepended one
// after another grow by a digit only when the integer part overflows, then a fraction for keys
// placed between two others. Writing a page's place writes its own row and no sibling's.

const DIGITS = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const FIRST = "a0";
const SMALLEST = `A${"0".repeat(26)}`;

function refused(key: string): never {
  throw new ConvexError({ code: "INVALID_ORDER", key });
}

function digit(char: string | undefined, key: string): number {
  const index = char === undefined ? -1 : DIGITS.indexOf(char);
  return index < 0 ? refused(key) : index;
}

/** The integer part of `key`: its head letter and as many digits as the head says. */
function integer(key: string): string {
  const head = key.charCodeAt(0);
  const length =
    head >= 97 && head <= 122 ? head - 97 + 2 : head >= 65 && head <= 90 ? 90 - head + 2 : 0;
  if (length === 0 || key.length < length) refused(key);
  return key.slice(0, length);
}

/** The integer one above `whole`, or `undefined` past the largest. */
function above(whole: string): string | undefined {
  const head = whole[0] ?? refused(whole);
  const digits = whole.slice(1).split("");
  for (let at = digits.length - 1; at >= 0; at--) {
    const next = digit(digits[at], whole) + 1;
    if (next < DIGITS.length) {
      digits[at] = DIGITS[next] ?? refused(whole);
      return head + digits.join("");
    }
    digits[at] = "0";
  }
  if (head === "Z") return "a0";
  if (head === "z") return undefined;
  const raised = String.fromCharCode(head.charCodeAt(0) + 1);
  if (raised > "a") digits.push("0");
  else digits.pop();
  return raised + digits.join("");
}

/** The integer one below `whole`, or `undefined` past the smallest. */
function below(whole: string): string | undefined {
  const head = whole[0] ?? refused(whole);
  const digits = whole.slice(1).split("");
  const top = DIGITS[DIGITS.length - 1] ?? refused(whole);
  for (let at = digits.length - 1; at >= 0; at--) {
    const next = digit(digits[at], whole) - 1;
    if (next >= 0) {
      digits[at] = DIGITS[next] ?? refused(whole);
      return head + digits.join("");
    }
    digits[at] = top;
  }
  if (head === "a") return `Z${top}`;
  if (head === "A") return undefined;
  const lowered = String.fromCharCode(head.charCodeAt(0) - 1);
  if (lowered < "Z") digits.push(top);
  else digits.pop();
  return lowered + digits.join("");
}

/** A fraction between `low` and `high` (unbounded when `undefined`), neither ending in `0`. */
function middle(low: string, high: string | undefined): string {
  if (high !== undefined) {
    let shared = 0;
    while ((low[shared] ?? "0") === high[shared]) shared++;
    if (shared > 0) return high.slice(0, shared) + middle(low.slice(shared), high.slice(shared));
  }
  const from = low === "" ? 0 : digit(low[0], low);
  const to = high === undefined ? DIGITS.length : digit(high[0], high);
  if (to - from > 1) return DIGITS[Math.round((from + to) / 2)] ?? refused(low);
  if (high !== undefined && high.length > 1) return high.slice(0, 1);
  return (DIGITS[from] ?? refused(low)) + middle(low.slice(1), undefined);
}

/**
 * A key that sorts after `low` and before `high`: the first key when both are `null`, before
 * `high` when `low` is `null`, after `low` when `high` is `null`.
 */
export function between(low: string | null, high: string | null): string {
  if (low !== null && high !== null && low >= high) refused(high);
  if (low === null) {
    if (high === null) return FIRST;
    const whole = integer(high);
    if (whole === SMALLEST) return whole + middle("", high.slice(whole.length));
    if (whole < high) return whole;
    return below(whole) ?? refused(high);
  }
  const whole = integer(low);
  const fraction = low.slice(whole.length);
  if (high === null) return above(whole) ?? whole + middle(fraction, undefined);
  const upper = integer(high);
  if (whole === upper) return whole + middle(fraction, high.slice(upper.length));
  const next = above(whole) ?? refused(low);
  return next < high ? next : whole + middle(fraction, undefined);
}
