import {
  createUsernamePasskeyHooks,
  type PasskeyClientFailure,
} from "@convex-dev/auth/methods/username-passkey/react-custom";
import { Passkey } from "react-native-passkey";

/**
 * Convex Auth's username and passkey hooks on this device's ceremonies: the system's passkey sheet
 * through `react-native-passkey`, for the deployment's `RP_ID` (the app's associated domain and
 * asset links). A phone offers no passkey autofill in a field, so autofill reports unavailable.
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
});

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
