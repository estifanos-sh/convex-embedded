import type { PeerRoom } from "@estifanos-sh/convex-embedded/browser";

/** A member of a room, named by the app's own `members` row for their user, or "Someone". */
export interface Named {
  readonly user: string;
  readonly name: string;
}

/**
 * Who edits together while the deployment is out of reach: the members this device is linked to
 * directly (`direct`), those who get the edits once it is back online (`later`), and the words for
 * everyone editing now, this person's other device first.
 */
export interface Together {
  readonly direct: readonly Named[];
  readonly later: readonly Named[];
  readonly together: readonly string[];
}

/** "Mina", "Mina and Alex", "Mina, Alex and Sam". */
export function listed(names: readonly string[]): string {
  const last = names.at(-1) ?? "";
  return names.length < 2 ? last : `${names.slice(0, -1).join(", ")} and ${last}`;
}

/**
 * A space's room as its offline line says it (`client.peers()`, docs/spec/sync/peers.yaml,
 * Observed), or `undefined` when this device is linked to nobody in it. A member is named by the
 * user id the space's verified keyring log names; the name is never a guess.
 */
export function gathered(
  room: PeerRoom,
  names: ReadonlyMap<string, string>,
  me: string,
): Together | undefined {
  const named = (user: string): Named => ({ user, name: names.get(user) ?? "Someone" });
  const others = room.members.filter((member) => member.user !== me);
  const direct = others.filter((member) => member.via !== null).map((member) => named(member.user));
  const later = others.filter((member) => member.via === null).map((member) => named(member.user));
  const mine = room.members.some((member) => member.user === me && member.via !== null);
  if (direct.length === 0 && !mine) return undefined;
  return {
    direct,
    later,
    together: [...(mine ? ["your other device"] : []), ...direct.map((member) => member.name)],
  };
}
