import { api } from "$convex/_generated/api";
import { useQuery } from "convex/react";
import type { ReactNode } from "react";

import { QueryBoundary } from "./boundary";
import { decodePending } from "./failure";

import { spaceName, title, type Space } from "../../lib/workspace";

/**
 * A space's name: a shared space's from `spaces:list`, a private one's read with `pages:get` of
 * its home, whose sealed title waits for this space alone; `undefined` while it loads.
 */
export function useSpaceName(space: Space): string | undefined {
  const listed = spaceName(space);
  const home = space.space.home;
  const answer = useQuery(
    api.pages.get,
    listed === undefined && home !== undefined ? { id: home } : "skip",
  );
  if (listed !== undefined) return listed || "Untitled space";
  if (answer === undefined) return undefined;
  return (answer === null ? "" : title(answer.page)) || "Untitled space";
}

/**
 * One space's region: what its queries throw shows as `sealed` where the device waits on the
 * space's key (`EMBEDDED_PENDING`), so a private space a locked device cannot open leaves the
 * other spaces usable; any other failure rethrows to the screen's boundary.
 */
export function SpaceBoundary({ children, sealed }: { children: ReactNode; sealed: ReactNode }) {
  return (
    <QueryBoundary
      fallback={(error) => {
        if (decodePending(error) === undefined) throw error;
        return sealed;
      }}
    >
      {children}
    </QueryBoundary>
  );
}
