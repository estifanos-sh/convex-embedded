import { useConvexAuth, useQuery } from "convex/react";
import type { ReactNode } from "react";

import { api } from "../../convex/_generated/api.ts";
import { SignIn } from "./sign-in.tsx";
import { Quiet } from "./ui.tsx";
import { Workspace } from "./workspace.tsx";

/** The sign-in screen, or the workspace once a session is on this machine. */
export function App(): ReactNode {
  const { isLoading, isAuthenticated } = useConvexAuth();
  if (isLoading) return <Waiting />;
  if (!isAuthenticated) return <SignIn />;
  return <Named />;
}

/** The workspace of the signed-in person, once their name is on this device (`people.me`). */
function Named(): ReactNode {
  const me = useQuery(api.people.me, {});
  if (me === undefined || me === null) return <Waiting />;
  return <Workspace key={me.user} me={me} />;
}

function Waiting(): ReactNode {
  return (
    <box flexGrow={1} alignItems="center" justifyContent="center">
      <Quiet>…</Quiet>
    </box>
  );
}
