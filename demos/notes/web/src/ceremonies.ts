import type { PasskeyClientFailure } from "@convex-dev/auth/methods/username-passkey/react-custom";

import type { Ceremonies } from "../../lib/passkeys";

/** The browser's passkey sheet, on WebAuthn's JSON options and answering its JSON wire. */
export const ceremonies: Ceremonies = {
  register: async (options) => {
    try {
      const made = await navigator.credentials.create({
        publicKey: PublicKeyCredential.parseCreationOptionsFromJSON(options),
      });
      if (
        !(made instanceof PublicKeyCredential) ||
        !(made.response instanceof AuthenticatorAttestationResponse)
      ) {
        return { success: false, userError: { error: "OTHER_ERROR", cause: made } };
      }
      return {
        success: true,
        response: {
          id: made.id,
          rawId: made.id,
          type: "public-key",
          response: {
            clientDataJSON: encode(made.response.clientDataJSON),
            attestationObject: encode(made.response.attestationObject),
            transports: made.response.getTransports(),
          },
        },
      };
    } catch (cause) {
      return refused(cause);
    }
  },
  authenticate: async (options) => {
    try {
      const used = await navigator.credentials.get({
        publicKey: PublicKeyCredential.parseRequestOptionsFromJSON(options),
      });
      if (
        !(used instanceof PublicKeyCredential) ||
        !(used.response instanceof AuthenticatorAssertionResponse)
      ) {
        return { success: false, userError: { error: "OTHER_ERROR", cause: used } };
      }
      const handle = used.response.userHandle;
      return {
        success: true,
        response: {
          id: used.id,
          rawId: used.id,
          type: "public-key",
          response: {
            clientDataJSON: encode(used.response.clientDataJSON),
            authenticatorData: encode(used.response.authenticatorData),
            signature: encode(used.response.signature),
            userHandle: handle === null ? null : encode(handle),
          },
        },
      };
    } catch (cause) {
      return refused(cause);
    }
  },
};

/** Base64url without padding, as WebAuthn's JSON writes binary. */
function encode(bytes: ArrayBuffer): string {
  let binary = "";
  for (const byte of new Uint8Array(bytes)) binary += String.fromCharCode(byte);
  return btoa(binary).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
}

/** A ceremony's failure as Convex Auth names it, by the `DOMException` the browser threw. */
function refused(cause: unknown): PasskeyClientFailure {
  const name = cause instanceof DOMException ? cause.name : undefined;
  switch (name) {
    case "NotAllowedError":
    case "AbortError":
      return { success: false, userError: { error: "CEREMONY_ABORTED" } };
    case "InvalidStateError":
      return { success: false, userError: { error: "PASSKEY_ALREADY_REGISTERED" } };
    case "NotSupportedError":
      return { success: false, userError: { error: "WEBAUTHN_UNSUPPORTED" } };
    default:
      return { success: false, userError: { error: "OTHER_ERROR", cause } };
  }
}
