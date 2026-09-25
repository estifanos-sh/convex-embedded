import { ConvexError } from "convex/values";

import type { AdmissionCode } from "./refusal";

/** The typed error an inadmissible append answers, on the deployment and the device alike. */
export function inadmissible(
  refusal: AdmissionCode,
): ConvexError<{ code: "EMBEDDED_INADMISSIBLE"; refusal: AdmissionCode }> {
  return new ConvexError({ code: "EMBEDDED_INADMISSIBLE", refusal });
}
