import { useSignInWithUsernamePasskey } from "@convex-dev/auth/methods/username-passkey/react";
import { useEffect, useState, type ReactElement } from "react";

import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Field, FieldDescription, FieldError, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { api } from "~convex/_generated/api";

import { explain, type Refused } from "../../lib/passkey";

/**
 * Signing in with a username and a passkey (`convex/auth.ts`): a free username makes an account
 * with a new passkey, a taken one asks for its passkey, and the browser offers its stored passkeys
 * in the field itself. A browser's keys load once it is signed in, so its mark first shows on the
 * sidebar after this screen.
 */
export function SignIn(): ReactElement {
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
    <main className="flex min-h-svh items-center justify-center bg-muted p-6">
      <Card className="w-full max-w-sm">
        <CardHeader className="text-center">
          <CardTitle className="text-xl">
            <h1>Sign in</h1>
          </CardTitle>
          <CardDescription>Your pages on every device, online or not.</CardDescription>
        </CardHeader>
        <CardContent>
          <form
            onSubmit={(event) => {
              event.preventDefault();
              setRefused(null);
              void signIn({ username: draft }).then((result) => {
                if (result.status === "error") setRefused(result.userError);
              });
            }}
          >
            <FieldGroup>
              <Field data-invalid={message === null ? undefined : true}>
                <FieldLabel htmlFor="username">Username</FieldLabel>
                <Input
                  id="username"
                  autoComplete="username webauthn"
                  autoFocus
                  required
                  disabled={pending}
                  aria-invalid={message === null ? undefined : true}
                  value={draft}
                  onChange={(event) => setDraft(event.currentTarget.value)}
                />
                {message === null ? null : <FieldError>{message}</FieldError>}
              </Field>
              <Field>
                <Button type="submit" disabled={pending || draft.trim() === ""}>
                  {pending ? <Spinner data-icon="inline-start" /> : null}
                  {pending ? "Waiting for your passkey…" : "Continue with passkey"}
                </Button>
                <FieldDescription className="text-center">
                  A new username creates an account. One you already have asks for its passkey.
                </FieldDescription>
              </Field>
            </FieldGroup>
          </form>
        </CardContent>
      </Card>
    </main>
  );
}
