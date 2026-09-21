/**
 * The one place tests mint document ids.
 *
 * @remarks
 * Every id here is either produced by the production constructor or checked against the production
 * grammar before it is handed out, so a fixture cannot mint something the discriminator under test
 * would classify as the other kind. Hand-rolled fixture ids that `owner` silently rejected
 * are how four tests came to assert hosted ids as the expected result.
 *
 * This module stays free of test-runner imports so browser-side harnesses can use it too.
 *
 * @internal
 */
import type { GenericId } from "convex/values";

import { Ids, owner } from "../../src/runtime/doc";

const ids = new Ids();

/** A fresh local id from the production minter. */
export function freshId<T extends string>(table: T): GenericId<T> {
  return ids.fresh(table);
}

/**
 * A local id that is stable for `index`, for fixtures that must name the same row twice.
 *
 * `freshId` draws a random prefix and an ascending counter, so it cannot serve a seed that needs
 * the same id on every run. This builds the same shape and then refuses to return it unless the
 * production grammar accepts it.
 */
export function localIdForIndex(table: string, index: number): string {
  return localIdFromHex(table, index.toString(16));
}

/** A local id that is stable for `key`, for fixtures that name rows by a word rather than a number. */
export function localIdForKey(table: string, key: string): string {
  let hex = "";
  for (let index = 0; index < key.length; index += 1) {
    hex += key.charCodeAt(index).toString(16);
  }
  return localIdFromHex(table, hex);
}

function localIdFromHex(table: string, hex: string): string {
  const id = `${table}|${hex.padStart(32, "0")}`;
  if (owner(id) !== table) {
    throw new Error(`Fixture minted ${JSON.stringify(id)}, which is not a local id for ${table}.`);
  }
  return id;
}

const HOSTED_LENGTH = 32;
const HOSTED_ALPHABET = "0123456789abcdefghjkmnpqrstvwxyz";
/**
 * Convex's own document id grammar: exactly {@link HOSTED_LENGTH} characters of the base32 alphabet
 * the backend mints from, which carries no `i`, `l`, `o`, or `u`.
 *
 * @remarks
 * The product has no hosted-id discriminator to borrow — a hosted id belongs to the deployment —
 * so this is the one definition of the shape, and both the fixture constructor and `toBeHostedId`
 * are implemented from it. A negation is not a grammar: `""`, `"undefined"` and a mangled local id
 * all fail to look local, and a matcher that only asks that cannot tell a real hosted id from a
 * corrupted one.
 */
const HOSTED_ID_SHAPE = /^[0-9a-hjkmnp-tv-z]{32}$/;

/** True when `id` matches Convex's hosted document id grammar. */
export function isHostedIdShape(id: string): boolean {
  return HOSTED_ID_SHAPE.test(id);
}

let hostedCounter = 0;

/**
 * A hosted Convex id, in the base32 alphabet the backend uses.
 *
 * No hosted id carries the `|` separator, so one cannot drift into satisfying the local grammar
 * however the fixture is edited later.
 */
export function hostedId(): string {
  hostedCounter += 1;
  let digits = "";
  for (let rest = hostedCounter; digits.length < HOSTED_LENGTH; rest = Math.floor(rest / 32)) {
    digits = `${HOSTED_ALPHABET[rest % 32] ?? "0"}${digits}`;
  }
  const id = `k${digits.slice(1)}`;
  if (owner(id) !== undefined) {
    throw new Error(`Fixture minted a hosted id that reads as local: ${id}`);
  }
  if (!isHostedIdShape(id)) {
    throw new Error(`Fixture minted ${JSON.stringify(id)}, which is not a hosted Convex id.`);
  }
  return id;
}

/** A hosted id a test names by label: the label's letters in the backend's alphabet, zero-padded. */
export function hostedIdNamed(label: string): string {
  const letters = [...label.toLowerCase()].map((c) => (HOSTED_ALPHABET.includes(c) ? c : "x"));
  const id = letters.join("").padEnd(HOSTED_LENGTH, "0");
  if (!isHostedIdShape(id)) throw new Error(`${label} does not name a hosted id`);
  return id;
}

/** A fixture's hosted id as the table's branded id; the brand is the only thing minted here. */
export const branded = <T extends string>(table: T, id: string): GenericId<T> => id as GenericId<T>;
