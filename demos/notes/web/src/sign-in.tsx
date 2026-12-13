import {
  useSignInWithUsernamePasskey,
  type SignInWithUsernamePasskeyResult,
} from "@convex-dev/auth/methods/username-passkey/react";
import { useEffect, useState, type ReactElement, type ReactNode } from "react";

import { Button } from "@/components/ui/button";
import { Field, FieldError, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { api } from "~convex/_generated/api";

import { decodeCode, explain, type Refused } from "../../lib/passkey";
import { Mosaic } from "./mosaic";
import { Details } from "./ui";

/**
 * Signing in with a username and a passkey (`convex/auth.ts`): a free username makes an account
 * with a new passkey, a taken one asks for its passkey, and the browser offers its stored passkeys
 * in the field itself. The field and its button sit beside the mosaic on a wide screen and under
 * it on a narrow one. A browser's keys load once it is signed in, so its mark first shows on the
 * sidebar after this screen. A terminal's sign-in shows its `heading` above the field, offers no
 * stored passkeys in the field, and hears each completed ceremony through `onSignedIn`.
 */
export function SignIn(props: {
  heading?: ReactNode;
  onSignedIn?: (result: Extract<SignInWithUsernamePasskeyResult, { status: "complete" }>) => void;
}): ReactElement {
  const { signIn, pending, autofill } = useSignInWithUsernamePasskey(api.auth);
  const [draft, setDraft] = useState("");
  const [refused, setRefused] = useState<Refused | null>(null);
  // Autofill runs before the person does anything; a failure it cannot name is not theirs to
  // read, and the submit reports the same failure when they act.
  const offered = autofill.lastError?.error === "OTHER_ERROR" ? null : autofill.lastError;
  const shown = refused ?? offered;
  const message = shown === null ? null : explain(shown);
  useEffect(() => {
    document.title = "Sign in";
  }, []);
  return (
    <main className="flex min-h-svh flex-col bg-background p-3 [--primary-foreground:var(--brand-content)] [--primary:var(--brand-base)] [--ring:var(--brand-base)] md:landscape:flex-row-reverse">
      <Mosaic className="min-h-48 flex-1 rounded-3xl md:landscape:rounded-xl" />
      <div className="flex justify-center px-3 pt-7 pb-5 md:landscape:w-[44%] md:landscape:items-center md:landscape:p-6">
        <form
          className="w-full max-w-[360px]"
          onSubmit={(event) => {
            event.preventDefault();
            setRefused(null);
            void signIn({ username: draft }).then((result) => {
              if (result.status === "error") setRefused(result.userError);
              else props.onSignedIn?.(result);
            });
          }}
        >
          <FieldGroup className="gap-3">
            {props.heading === undefined ? null : (
              <h1 className="text-lg font-semibold tracking-tight">{props.heading}</h1>
            )}
            <Field data-invalid={message === null ? undefined : true}>
              <FieldLabel htmlFor="username" className="sr-only">
                Username
              </FieldLabel>
              <Input
                id="username"
                placeholder="Username"
                autoComplete={props.onSignedIn === undefined ? "username webauthn" : "username"}
                required
                disabled={pending}
                aria-invalid={message === null ? undefined : true}
                value={draft}
                onChange={(event) => setDraft(event.currentTarget.value)}
              />
              {message === null ? null : <FieldError>{message}</FieldError>}
              {shown?.error === "OTHER_ERROR" ? <Details code={decodeCode(shown)} /> : null}
            </Field>
            <Button
              type="submit"
              className="disabled:bg-muted disabled:text-muted-foreground disabled:opacity-100"
              disabled={pending || draft.trim() === ""}
            >
              {pending ? <Spinner data-icon="inline-start" /> : null}
              {pending ? "Waiting for your passkey…" : "Continue with passkey"}
            </Button>
          </FieldGroup>
        </form>
      </div>
    </main>
  );
}
