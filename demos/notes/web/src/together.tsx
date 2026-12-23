import { useQuery } from "convex/react";
import { Fragment, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { useTogether } from "../../lib/hooks";
import { listed } from "../../lib/together";
import { standing } from "./lib/client";
import { Person } from "./mark";

/**
 * A page's line while the deployment is out of reach and this browser is linked directly to some
 * of the space's members (`client.peers()`, docs/spec/sync/peers.yaml, Observed): who edits
 * together now, and who gets it once this browser is back online. A member is named by the user
 * id the space's verified keyring log names, with their mark; the name is the app's own
 * `members` row for that user.
 */
export function Together(props: { space: Id<"spaces"> }): ReactElement | null {
  const space = useQuery(api.spaces.get, { id: props.space });
  const said = useTogether(standing, props.space, space?.member.user);
  if (said === undefined) return null;
  const { direct, later, together } = said;
  return (
    <p className="together" role="status">
      No internet.{" "}
      {direct.map((member) => (
        <Fragment key={member.user}>
          <Person user={member.user} name={member.name} size={22} />{" "}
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
              <Person user={member.user} name={member.name} size={22} />{" "}
            </Fragment>
          ))}
          {listed(later.map((member) => member.name))} {later.length === 1 ? "gets" : "get"} it when
          you're back online.
        </>
      )}
    </p>
  );
}
