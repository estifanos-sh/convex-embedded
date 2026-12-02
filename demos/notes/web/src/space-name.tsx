import { useQuery } from "convex/react";
import type { ReactElement } from "react";

import { api } from "~convex/_generated/api";

import { spaceName, title, type Space } from "../../lib/workspace";

/**
 * A space's name: a shared space's from `spaces:list`, a private one's read with `pages:get` of
 * its home, whose sealed title waits for this space alone (and throws `EMBEDDED_PENDING` to the
 * region around it on a device that cannot open it). Nothing renders while it loads.
 */
export function SpaceName(props: { space: Space }): ReactElement {
  const listed = spaceName(props.space);
  const home = props.space.space.home;
  const answer = useQuery(
    api.pages.get,
    listed === undefined && home !== undefined ? { id: home } : "skip",
  );
  const name =
    listed ?? (answer === undefined ? undefined : answer === null ? "" : title(answer.page));
  return <>{name === undefined ? null : name || "Untitled space"}</>;
}
