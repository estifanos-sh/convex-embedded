import { useAuthActions } from "@convex-dev/auth/react";
import { useConvex } from "convex/react";
import { useEffect, useState, type ReactElement, type ReactNode } from "react";

import { Button } from "@/components/ui/button";
import { Field, FieldError, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";

import { decodeCode, explain, type Refused } from "../../lib/passkey";
import { Passkeys, type Signed, type Tokens } from "../../lib/passkeys";
import { ceremonies } from "./ceremonies";
import { Mosaic } from "./mosaic";
import { Details } from "./ui";

/** Where the form stands: taking input, or waiting on a sign-in's passkey. */
type Phase =
  | { readonly kind: "idle"; readonly refused: Refused | null }
  | { readonly kind: "asking" };

/**
 * Signing in with a passkey (`convex/auth.ts`): one button whose browser sheet offers every passkey
 * for the deployment's `RP_ID`, the chosen one naming the account; Create account asks a name for
 * a new account's passkey. The form sits beside the mosaic on a wide screen and under it on a
 * narrow one. A browser's keys load once it is signed in, so its mark first shows on the sidebar
 * after this screen. A terminal's sign-in shows its `heading` above the form and takes the session
 * through `onSignedIn` instead of keeping it here.
 */
export function SignIn(props: {
  heading?: ReactNode;
  onSignedIn?: (tokens: Tokens) => void;
}): ReactElement {
  const convex = useConvex();
  const { setSession } = useAuthActions();
  const [passkeys] = useState(() => new Passkeys(convex, ceremonies));
  const [creating, setCreating] = useState(false);
  const [draft, setDraft] = useState("");
  const [phase, setPhase] = useState<Phase>({ kind: "idle", refused: null });
  const pending = phase.kind === "asking";
  const shown = phase.kind === "idle" ? phase.refused : null;
  const message = shown === null ? null : explain(shown);
  useEffect(() => {
    document.title = "Sign in";
  }, []);
  const ask = (signed: Promise<Signed>) => {
    setPhase({ kind: "asking" });
    void signed.then(async (result) => {
      if (result.status === "error") return setPhase({ kind: "idle", refused: result.userError });
      if (props.onSignedIn === undefined) await setSession(result.tokens);
      else props.onSignedIn(result.tokens);
    });
  };
  return (
    <main className="flex min-h-svh flex-col bg-background p-3 [--primary-foreground:var(--brand-content)] [--primary:var(--brand-base)] [--ring:var(--brand-base)] md:landscape:flex-row-reverse">
      <Mosaic className="min-h-48 flex-1 rounded-3xl md:landscape:rounded-xl" />
      <div className="flex justify-center px-3 pt-7 pb-5 md:landscape:w-[44%] md:landscape:items-center md:landscape:p-6">
        <form
          className="w-full max-w-[360px]"
          onSubmit={(event) => {
            event.preventDefault();
            ask(creating ? passkeys.create(draft.trim()) : passkeys.signIn());
          }}
        >
          <FieldGroup className="gap-3">
            {props.heading === undefined ? null : (
              <h1 className="text-lg font-semibold tracking-tight">{props.heading}</h1>
            )}
            <Field data-invalid={message === null ? undefined : true}>
              {creating ? (
                <>
                  <FieldLabel htmlFor="username" className="sr-only">
                    Username
                  </FieldLabel>
                  <Input
                    id="username"
                    placeholder="Username"
                    autoComplete="username"
                    autoFocus
                    required
                    disabled={pending}
                    aria-invalid={message === null ? undefined : true}
                    value={draft}
                    onChange={(event) => setDraft(event.currentTarget.value)}
                  />
                </>
              ) : null}
              {message === null ? null : <FieldError>{message}</FieldError>}
              {shown?.error === "OTHER_ERROR" ? <Details code={decodeCode(shown)} /> : null}
            </Field>
            <Button
              type="submit"
              className="disabled:bg-muted disabled:text-muted-foreground disabled:opacity-100"
              disabled={pending || (creating && draft.trim() === "")}
            >
              {pending ? <Spinner data-icon="inline-start" /> : null}
              {pending
                ? "Waiting for your passkey…"
                : creating
                  ? "Create account"
                  : "Sign in with passkey"}
            </Button>
            <Button
              type="button"
              variant="ghost"
              disabled={pending}
              onClick={() => {
                setCreating(!creating);
                setPhase({ kind: "idle", refused: null });
              }}
            >
              {creating ? "I have a passkey" : "Create account"}
            </Button>
          </FieldGroup>
        </form>
      </div>
    </main>
  );
}
