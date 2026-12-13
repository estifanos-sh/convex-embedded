import {
  createUsernamePasskeyHooks,
  type PasskeyAuthenticationResponse,
  type PasskeyClientFailure,
} from "@convex-dev/auth/methods/username-passkey/react-custom";
import { Passkey } from "react-native-passkey";

import { device } from "./device";

/**
 * Convex Auth's username and passkey hooks on this device's ceremonies: the system's passkey sheet
 * through `react-native-passkey`, for the deployment's `RP_ID` (the app's associated domain and
 * asset links), and passkey autofill through `NotesDevice`, which offers the passkeys in the
 * username field's suggestions on Convex Auth's challenge bound to no user. Convex Auth keeps that
 * request open while the form shows and aborts it before a modal sign-in, so the passkey chosen
 * there signs in with one biometric.
 */
export const { useSignInWithUsernamePasskey } = createUsernamePasskeyHooks({
  isSupported: () => Passkey.isSupported(),
  register: async (options) => {
    try {
      const made = await Passkey.create({
        ...options,
        excludeCredentials: options.excludeCredentials.map(descriptor),
      });
      return {
        success: true,
        response: {
          id: made.id,
          rawId: made.rawId,
          type: "public-key",
          response: {
            clientDataJSON: made.response.clientDataJSON,
            attestationObject: made.response.attestationObject,
            transports: made.response.transports ?? null,
          },
        },
      };
    } catch (cause) {
      return refused(cause);
    }
  },
  authenticate: async (options) => {
    try {
      const used = await Passkey.get({
        ...options,
        allowCredentials: options.allowCredentials.map(descriptor),
      });
      return {
        success: true,
        response: {
          id: used.id,
          // A credential's `rawId` is its `id`, both base64url; Android's answer can omit it.
          rawId: used.rawId ?? used.id,
          type: "public-key",
          response: {
            clientDataJSON: used.response.clientDataJSON,
            authenticatorData: used.response.authenticatorData,
            signature: used.response.signature,
            userHandle: used.response.userHandle ?? null,
          },
        },
      };
    } catch (cause) {
      return refused(cause);
    }
  },
  autofill: {
    isAvailable: async () => device.autofillAvailable(),
    authenticate: async (options, signal) => {
      if (signal.aborted) return { success: false, userError: { error: "CEREMONY_ABORTED" } };
      const cancel = () => void device.cancelAutofill();
      signal.addEventListener("abort", cancel);
      try {
        const response = decodeAssertion(await device.autofill(JSON.stringify(options)));
        return response === undefined
          ? { success: false, userError: { error: "OTHER_ERROR", cause: "malformed assertion" } }
          : { success: true, response };
      } catch (cause) {
        return codeOf(cause) === "E_ABORTED"
          ? { success: false, userError: { error: "CEREMONY_ABORTED" } }
          : { success: false, userError: { error: "OTHER_ERROR", cause } };
      } finally {
        signal.removeEventListener("abort", cancel);
      }
    },
  },
});

/** A passkey assertion's WebAuthn JSON as `NotesDevice` answers it, `undefined` for any other text. */
function decodeAssertion(text: string): PasskeyAuthenticationResponse | undefined {
  const parsed: unknown = JSON.parse(text);
  if (typeof parsed !== "object" || parsed === null) return undefined;
  if (!("id" in parsed) || typeof parsed.id !== "string") return undefined;
  if (!("response" in parsed) || typeof parsed.response !== "object" || parsed.response === null) {
    return undefined;
  }
  const answer = parsed.response;
  const field = (name: string): string | undefined => {
    const value: unknown = name in answer ? Reflect.get(answer, name) : undefined;
    return typeof value === "string" ? value : undefined;
  };
  const clientDataJSON = field("clientDataJSON");
  const authenticatorData = field("authenticatorData");
  const signature = field("signature");
  if (clientDataJSON === undefined || authenticatorData === undefined || signature === undefined) {
    return undefined;
  }
  const rawId = "rawId" in parsed && typeof parsed.rawId === "string" ? parsed.rawId : parsed.id;
  return {
    id: parsed.id,
    rawId,
    type: "public-key",
    response: {
      clientDataJSON,
      authenticatorData,
      signature,
      userHandle: field("userHandle") ?? null,
    },
  };
}

/** The code an Expo module's rejection carries. */
function codeOf(cause: unknown): string | undefined {
  return typeof cause === "object" &&
    cause !== null &&
    "code" in cause &&
    typeof cause.code === "string"
    ? cause.code
    : undefined;
}

/**
 * A credential the deployment names, by its id: its transports are a hint the platform sheet
 * finds for itself, and the library types them narrower than the wire.
 */
function descriptor(named: { id: string; type: "public-key" }): { id: string; type: "public-key" } {
  return { id: named.id, type: named.type };
}

/** A ceremony's failure as Convex Auth's flows name it, by the library's `error` code. */
function refused(cause: unknown): PasskeyClientFailure {
  const code =
    typeof cause === "object" &&
    cause !== null &&
    "error" in cause &&
    typeof cause.error === "string"
      ? cause.error
      : undefined;
  switch (code) {
    case "UserCancelled":
    case "TimedOut":
    case "Aborted":
      return { success: false, userError: { error: "CEREMONY_ABORTED" } };
    case "CredentialAlreadyExists":
      return { success: false, userError: { error: "PASSKEY_ALREADY_REGISTERED" } };
    case "NotSupported":
      return { success: false, userError: { error: "WEBAUTHN_UNSUPPORTED" } };
    default:
      return { success: false, userError: { error: "OTHER_ERROR", cause } };
  }
}
