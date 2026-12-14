import type {
  PasskeyAuthenticationResponse,
  PasskeyClientFailure,
  PasskeyRegistrationResponse,
  WireCreationOptions,
  WireRequestOptions,
} from "@convex-dev/auth/methods/username-passkey/react-custom";
import type { ConvexReactClient } from "convex/react";
import type { FunctionArgs, FunctionReturnType } from "convex/server";

import { api } from "../convex/_generated/api.ts";
import type { Refused } from "./passkey.ts";

/** A platform's passkey ceremonies: the system sheet making a passkey, or using one. */
export type Ceremonies = {
  readonly register: (
    options: WireCreationOptions,
  ) => Promise<{ success: true; response: PasskeyRegistrationResponse } | PasskeyClientFailure>;
  readonly authenticate: (
    options: WireRequestOptions,
  ) => Promise<{ success: true; response: PasskeyAuthenticationResponse } | PasskeyClientFailure>;
};

type Finished = FunctionReturnType<typeof api.auth.finishSignInWithUsernamePasskey>;

/** The session a finished sign-in minted, as Convex Auth's `setSession` takes it. */
export type Tokens = Extract<Finished, { status: "complete" }>["tokens"];

/** A sign-in's answer: its session, or why it was refused. */
export type Signed =
  | { readonly status: "complete"; readonly tokens: Tokens }
  | { readonly status: "error"; readonly userError: Refused };

/**
 * Passkey sign-in (`convex/auth.ts`) on a platform's ceremonies. Signing in is one request on the
 * deployment's challenge bound to no user, so the system sheet offers every passkey for `RP_ID`
 * from every provider and the passkey chosen names the account. A username is asked only to create
 * an account, where it names the new passkey and the person; a taken one is refused before any
 * ceremony.
 */
export class Passkeys {
  readonly #convex: ConvexReactClient;
  readonly #ceremonies: Ceremonies;

  constructor(convex: ConvexReactClient, ceremonies: Ceremonies) {
    this.#convex = convex;
    this.#ceremonies = ceremonies;
  }

  async signIn(): Promise<Signed> {
    try {
      const { options } = await this.#convex.mutation(
        api.auth.startAutofillSignInWithUsernamePasskey,
        {},
      );
      const used = await this.#ceremonies.authenticate(options);
      if (!used.success) return { status: "error", userError: used.userError };
      return Passkeys.#settled(
        await this.#convex.mutation(api.auth.finishSignInWithUsernamePasskey, {
          response: Passkeys.#assertion(used.response),
        }),
      );
    } catch (cause) {
      return { status: "error", userError: { error: "OTHER_ERROR", cause } };
    }
  }

  async create(username: string): Promise<Signed> {
    try {
      const start = await this.#convex.mutation(api.auth.startSignInWithUsernamePasskey, {
        username,
      });
      if (!start.success) return { status: "error", userError: start.userError };
      if (start.step !== "register") {
        return { status: "error", userError: { error: "USERNAME_TAKEN" } };
      }
      const made = await this.#ceremonies.register(start.options);
      if (!made.success) return { status: "error", userError: made.userError };
      return Passkeys.#settled(
        await this.#convex.mutation(api.auth.finishSignUpWithUsernamePasskey, {
          username,
          response: Passkeys.#attestation(made.response),
        }),
      );
    } catch (cause) {
      return { status: "error", userError: { error: "OTHER_ERROR", cause } };
    }
  }

  // The finish mutations' validators are exact: a response carries only these fields, and an
  // absent optional one is left out rather than null.
  static #assertion(
    used: PasskeyAuthenticationResponse,
  ): FunctionArgs<typeof api.auth.finishSignInWithUsernamePasskey>["response"] {
    const { clientDataJSON, authenticatorData, signature, userHandle } = used.response;
    return {
      id: used.id,
      rawId: used.rawId,
      type: "public-key",
      response: {
        clientDataJSON,
        authenticatorData,
        signature,
        ...(userHandle == null ? {} : { userHandle }),
      },
      clientExtensionResults: {},
    };
  }

  static #attestation(
    made: PasskeyRegistrationResponse,
  ): FunctionArgs<typeof api.auth.finishSignUpWithUsernamePasskey>["response"] {
    const { clientDataJSON, attestationObject, transports } = made.response;
    return {
      id: made.id,
      rawId: made.rawId,
      type: "public-key",
      response: {
        clientDataJSON,
        attestationObject,
        ...(transports == null ? {} : { transports }),
      },
      clientExtensionResults: {},
    };
  }

  static #settled(
    finished: Finished | FunctionReturnType<typeof api.auth.finishSignUpWithUsernamePasskey>,
  ): Signed {
    return finished.status === "complete"
      ? { status: "complete", tokens: finished.tokens }
      : { status: "error", userError: finished.userError };
  }
}
