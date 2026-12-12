import type { PeerMember } from "@estifanos-sh/convex-embedded/browser";
import { usePaginatedQuery, useQuery } from "convex/react";
import { Fragment, useSyncExternalStore, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { client } from "./lib/client";
import { Person } from "./mark";

const subscribe = (listener: () => void): (() => void) => client.subscribeToPeers(listener);
const read = () => client.peers();
const watch = (listener: () => void): (() => void) => client.subscribeToConnectionState(listener);
/** Out of reach of the deployment after reaching it once: a write in flight does not change it. */
const offline = (): boolean => {
  const connection = client.connectionState();
  return (
    !connection.isWebSocketConnected &&
    (connection.hasEverConnected || connection.connectionRetries > 0)
  );
};

/** "Mina", "Mina and Alex", "Mina, Alex and Sam". */
function listed(names: readonly string[]): string {
  const last = names.at(-1) ?? "";
  return names.length < 2 ? last : `${names.slice(0, -1).join(", ")} and ${last}`;
}

/**
 * A page's line while the deployment is out of reach and this browser is linked directly to some
 * of the space's members (`client.peers()`, docs/spec/sync/peers.yaml, Observed): who edits
 * together now, and who gets it once this browser is back online. A member is named by the user
 * id the space's verified keyring log names, with their mark; the name is the app's own
 * `members` row for that user.
 */
export function Together(props: { space: Id<"spaces"> }): ReactElement | null {
  const away = useSyncExternalStore(watch, offline);
  const rooms = useSyncExternalStore(subscribe, read);
  const space = useQuery(api.spaces.get, { id: props.space });
  const members = usePaginatedQuery(
    api.members.list,
    { space: props.space },
    { initialNumItems: 64 },
  );
  const room = rooms?.find((each) => each.audience === props.space);
  if (!away || room === undefined || space === undefined) return null;
  const me = space.member.user;
  const names = new Map(members.results.map((member) => [member.user, member.name]));
  const others = room.members.filter((member) => member.user !== me);
  const direct = others.filter((member) => member.via !== null);
  const later = others.filter((member) => member.via === null);
  const mine = room.members.some((member) => member.user === me && member.via !== null);
  if (direct.length === 0 && !mine) return null;
  const name = (member: PeerMember): string => names.get(member.user) ?? "Someone";
  const together = [...(mine ? ["your other device"] : []), ...direct.map(name)];
  return (
    <p className="together" role="status">
      No internet.{" "}
      {direct.map((member) => (
        <Fragment key={member.user}>
          <Person user={member.user} name={name(member)} size={22} />{" "}
        </Fragment>
      ))}
      You and {listed(together)} are editing directly
      {later.length === 0 ? (
        "."
      ) : (
        <>
          ;{" "}
          {later.map((member) => (
            <Fragment key={member.user}>
              <Person user={member.user} name={name(member)} size={22} />{" "}
            </Fragment>
          ))}
          {listed(later.map(name))} {later.length === 1 ? "gets" : "get"} it when you're back
          online.
        </>
      )}
    </p>
  );
}
