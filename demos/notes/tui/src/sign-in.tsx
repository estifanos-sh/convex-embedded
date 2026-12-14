import { spawn } from "node:child_process";

import { useAuthActions } from "@convex-dev/auth/react";
import { useKeyboard, useTerminalDimensions } from "@opentui/react";
import { useEffect, useState, useSyncExternalStore, type ReactNode } from "react";

import { callback, site } from "./lib/client.ts";
import { BOLD, Hints, said, tone } from "./ui.tsx";

/** The adoption of the session the browser sent: none yet, or the refusal it met. */
type Adopted = { readonly kind: "none" } | { readonly kind: "failed"; readonly said: string };

/**
 * Signing in through the browser, as `gh auth login` does: Enter opens the web app's sign-in page,
 * which runs the passkey ceremony there and posts the session back to this machine's loopback
 * (`lib/callback.ts`); the URL stays on screen for a browser that did not open. Esc stops listening.
 */
export function SignIn(): ReactNode {
  const { setSession } = useAuthActions();
  const state = useSyncExternalStore(callback.state.subscribe, callback.state.get);
  const [adopted, setAdopted] = useState<Adopted>({ kind: "none" });
  const { width } = useTerminalDimensions();

  useEffect(
    () =>
      callback.state.subscribe(() => {
        const now = callback.state.get();
        if (now.kind !== "signed") return;
        setSession(now.session).then(
          () => callback.settle(),
          (error: unknown) => setAdopted({ kind: "failed", said: said(error) }),
        );
      }),
    [setSession],
  );

  useKeyboard((key) => {
    if (key.name === "return" && state.kind !== "asked") {
      setAdopted({ kind: "none" });
      callback
        .open()
        .then(launch, (error: unknown) => setAdopted({ kind: "failed", said: said(error) }));
    } else if (key.name === "escape") callback.close();
  });

  return (
    <box flexGrow={1} alignItems="center" justifyContent="center">
      <box
        flexDirection="column"
        gap={1}
        width={Math.min(width - 4, Math.max(64, state.kind === "asked" ? state.url.length : 0))}
      >
        <text attributes={BOLD}>Sign in with your passkey</text>
        {state.kind === "asked" ? (
          <box flexDirection="column">
            <text>
              <span fg={tone.away}>●</span> Waiting for {site.host}…
            </text>
            <text fg={tone.muted} wrapMode="char">
              {state.url}
            </text>
          </box>
        ) : state.kind === "signed" ? (
          <text>
            <span fg={tone.live}>●</span> Signed in
          </text>
        ) : (
          <text fg={tone.muted}>Your browser signs you in on {site.host}.</text>
        )}
        {adopted.kind === "failed" ? <text fg={tone.refused}>{adopted.said}</text> : null}
        <Hints
          hints={
            state.kind === "asked"
              ? [["esc", "cancel"]]
              : [
                  ["⏎", "open browser"],
                  ["^c", "quit"],
                ]
          }
        />
      </box>
    </box>
  );
}

/** Opens `url` in the system's browser; where none opens, the URL on screen is the way in. */
function launch(url: string): void {
  const opener =
    process.platform === "darwin" ? "open" : process.platform === "win32" ? "explorer" : "xdg-open";
  // No opener on this machine fails the spawn: the URL is on screen to open by hand.
  spawn(opener, [url], { stdio: "ignore", detached: true })
    .on("error", () => undefined)
    .unref();
}
