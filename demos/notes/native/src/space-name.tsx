import { api } from "$convex/_generated/api";
import { useQuery } from "convex/react";
import type { ReactNode } from "react";

import { QueryBoundary } from "./boundary";
import { decodeUnheld } from "./failure";

import { named, spaceName, type Space } from "../../lib/workspace";

/**
 * A space's name: a shared space's from `spaces:list`, a private one's read with `spaces:name`,
 * whose sealed name waits for this space alone; `undefined` while it or the space loads.
 */
export function useSpaceName(space: Space | undefined): string | undefined {
  const listed = space === undefined ? undefined : spaceName(space);
  const answer = useQuery(
    api.spaces.name,
    space === undefined || listed !== undefined ? "skip" : { id: space.space._id },
  );
  if (space === undefined) return undefined;
  if (listed !== undefined) return listed || "Untitled space";
  if (answer === undefined) return undefined;
  return (answer === null ? "" : named(answer)) || "Untitled space";
}

/**
 * One space's region: what its queries throw shows as `sealed` where the device waits on the
 * space's key (`EMBEDDED_UNHELD`), so a private space a locked device cannot open leaves the
 * other spaces usable; any other failure rethrows to the screen's boundary.
 */
export function SpaceBoundary({ children, sealed }: { children: ReactNode; sealed: ReactNode }) {
  return (
    <QueryBoundary
      fallback={(error) => {
        if (decodeUnheld(error) === undefined) throw error;
        return sealed;
      }}
    >
      {children}
    </QueryBoundary>
  );
}
