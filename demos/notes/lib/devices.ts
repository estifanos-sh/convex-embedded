import type { FunctionReturnType } from "convex/server";

import type { devices, state } from "../convex/_embedded/keys.ts";

/** This device's keys as `_embedded/keys:state` answers them. Never log it: it holds the codes. */
export type Keys = FunctionReturnType<typeof state>;

/** One of the account's devices, as `_embedded/keys:devices` lists it. */
export type Device = FunctionReturnType<typeof devices>[number];

/**
 * Why `keys.state` lists a member unverified: `unpinned`, this device has not pinned their key yet;
 * `changed`, their space holds an older key of theirs than the one this device now reads.
 */
export type Unverified = Keys["unverified"][number]["kind"];

/** The members `keys.state` lists unverified, by user. */
export function unverifiedOf(keys: Keys | undefined): ReadonlyMap<string, Unverified> {
  return new Map((keys?.unverified ?? []).map(({ user, kind }) => [user, kind]));
}

/**
 * What a scanned or typed text is, read as `keys.unlock` reads it (docs/spec/sync/keys.yaml,
 * Texts): a code holds a letter, a fingerprint 40 digits and nothing else. The device decides what
 * the text does; this only tells a screen what to say while it does.
 */
export type Scanned =
  | { readonly kind: "code"; readonly text: string }
  | { readonly kind: "fingerprint"; readonly text: string };

/** Crockford base32's symbols, its aliases read as the symbols they stand for. */
const CROCKFORD = /^[0-9A-HJKMNP-TV-Z]{26}$/;

/** The symbols of `text` with every `-` and whitespace dropped as a separator, upper case. */
function symbols(text: string): string {
  return text.replace(/[-\s]/g, "").toUpperCase().replace(/O/g, "0").replace(/[IL]/g, "1");
}

/** A scanned or typed text as a code or a fingerprint, or `undefined` when it is neither. */
export function decodeScanned(text: string): Scanned | undefined {
  const bare = symbols(text);
  if (/^[0-9]{40}$/.test(bare))
    return { kind: "fingerprint", text: grouped(bare, [5, 5, 5, 5, 5, 5, 5, 5], " ") };
  if (CROCKFORD.test(bare) && /[A-Z]/.test(bare))
    return { kind: "code", text: grouped(bare, [7, 7, 6, 6], "-") };
  return undefined;
}

/** `bare` cut into groups of `sizes`, joined by `separator`. */
function grouped(bare: string, sizes: readonly number[], separator: string): string {
  const groups: string[] = [];
  let at = 0;
  for (const size of sizes) {
    groups.push(bare.slice(at, at + size));
    at += size;
  }
  return groups.join(separator);
}

/** What the Devices screen shows of this device's keys, without the codes themselves. */
export type Lock =
  | { readonly kind: "unloaded" }
  | {
      readonly kind: "locked";
      readonly fingerprint: string;
      /**
       * The recovery code this device's synced slot holds for its account, which unlocks it
       * (docs/spec/sync/keys.yaml, Recovery).
       */
      readonly recovery: string | null;
    }
  | {
      readonly kind: "unlocked";
      readonly fingerprint: string;
      /** The recovery code still to be written down and typed back, once only. */
      readonly recovery: string | null;
      readonly unverified: ReadonlyMap<string, Unverified>;
    };

/**
 * The text a locked device shows for one of the account's other devices to approve: `keys.state`'s
 * `request` (arch tap-approval §6), `null` while unlocked or on a device whose keys answer none.
 */
export function decodeRequest(keys: Keys | undefined): string | null {
  if (keys === undefined || !("request" in keys)) return null;
  const request: unknown = keys.request;
  return typeof request === "string" ? request : null;
}

/** The lock state a screen renders from `keys.state`'s answer, `undefined` while it loads. */
export function decodeLock(keys: Keys | undefined): Lock {
  if (keys === undefined) return { kind: "unloaded" };
  if (keys.kind === "locked")
    return { kind: "locked", fingerprint: keys.fingerprint, recovery: keys.recovery };
  return {
    kind: "unlocked",
    fingerprint: keys.fingerprint,
    recovery: keys.recovery,
    unverified: unverifiedOf(keys),
  };
}

/** The devices with this one first, then by name, as the Devices list shows them. */
export function ordered(listed: readonly Device[]): Device[] {
  return [...listed].sort((a, b) =>
    a.current === b.current ? a.name.localeCompare(b.name) : a.current ? -1 : 1,
  );
}
