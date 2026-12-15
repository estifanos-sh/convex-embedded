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
