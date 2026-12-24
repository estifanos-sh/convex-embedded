import { saying } from "./failure.ts";
import { listed } from "./together.ts";

/**
 * An invite link opened (docs/spec/sync/keys.yaml, Invited): `whole` with the text `keys.invite`
 * handed the share, which stands in the fragment no server receives, or `cut` when the link lost
 * its fragment, which no join can open.
 */
export type Invite = { readonly kind: "whole"; readonly text: string } | { readonly kind: "cut" };

/**
 * The invite a link names, `<site>/join#<text>` from whichever site minted it or
 * `convex-embedded-demo://join#<text>`, or `undefined` when it is no invite link.
 */
export function decodeInvite(link: string): Invite | undefined {
  const match = /^[a-z-]+:\/\/(?:[^/?#]+\/)?join\/?(?:\?[^#]*)?(?:#(.*))?$/.exec(link.trim());
  if (match === null) return undefined;
  const text = match[1] ?? "";
  return text === "" ? { kind: "cut" } : { kind: "whole", text };
}

/** What a link that is no invite says. */
export const NOT_AN_INVITE = saying(
  "This isn’t an invite link. Open the whole link you were sent.",
);

/** What a link someone used, or its inviter turned off, says. */
export const GONE =
  "Someone already joined with this link, or it was turned off. Ask for a new one.";

/** An invited space's name: its title, or a sealed one's, which no one outside can read. */
export function invitedTo(title: string | null): string {
  return title === null || title === "" ? "A sealed space" : title;
}

/**
 * "Mina invited you to edit. Alex and Sam are in it.", from the members loaded so far: "and
 * others" while more remain (`whole` false).
 */
export function invitation(
  inviter: string,
  role: "editor" | "viewer",
  names: readonly string[],
  whole: boolean,
): string {
  const verb = role === "editor" ? "edit" : "read";
  const among =
    names.length === 0
      ? ""
      : ` ${listed(whole ? names : [...names, "others"])} ${names.length === 1 && whole ? "is" : "are"} in it.`;
  return `${inviter} invited you to ${verb}.${among}`;
}
