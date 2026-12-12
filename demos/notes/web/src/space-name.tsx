import { useQuery } from "convex/react";
import type { ReactElement } from "react";

import { api } from "~convex/_generated/api";

import { named, spaceName, type Space } from "../../lib/workspace";

/**
 * A space's name: a shared space's from `spaces:list`, a private one's read with `spaces:name`,
 * whose sealed name waits for this space alone (and throws `EMBEDDED_UNHELD` to the
 * region around it on a device that cannot open it). Nothing renders while it loads.
 */
export function SpaceName(props: { space: Space }): ReactElement {
  const listed = spaceName(props.space);
  const answer = useQuery(
    api.spaces.name,
    listed === undefined ? { id: props.space.space._id } : "skip",
  );
  const name = listed ?? (answer === undefined ? undefined : answer === null ? "" : named(answer));
  return <>{name === undefined ? null : name || "Untitled space"}</>;
}
