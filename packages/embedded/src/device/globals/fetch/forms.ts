import type { Natives } from "../../engine";
import { Blob } from "../blobs/blob";
import { File } from "../blobs/file";
import { FormData } from "../blobs/form";

const CRLF = "\r\n";
const LONE_BREAK = /\r(?!\n)|(?<!\r)\n/g;
const ESCAPED = /([\r\n"])/g;

const crlf = (text: string): string => text.replace(LONE_BREAK, CRLF);

const escape = (text: string): string =>
  text.replace(ESCAPED, (found) =>
    found === "\n" ? "%0A" : found === "\r" ? "%0D" : found === '"' ? "%22" : "",
  );

/**
 * A body as form data and form data as a body, as Convex's `parseFormData` and `formDataToBlob`
 * (`udf-runtime/src/21_formdata.ts`) make them: a multipart body is parsed by the deployment, an
 * async operation a query or mutation is refused, and an url-encoded one by the `url` crate.
 */
export class Forms {
  constructor(readonly natives: Natives) {}

  /** `form` as a `multipart/form-data` body, its boundary drawn from `Math.random`. */
  encode(form: FormData): Blob {
    const boundary = `${Math.random()}${Math.random()}`.replace(".", "").slice(-28);
    const parts: unknown[] = [];
    const prefix = `--${boundary}\r\nContent-Disposition: form-data; name="`;
    for (const [name, value] of form) {
      if (typeof name !== "string") throw new TypeError("r.replace is not a function");
      const field = escape(crlf(name));
      if (typeof value === "string") {
        parts.push(prefix + field + '"' + CRLF + CRLF + crlf(value) + CRLF);
      } else if (value instanceof File) {
        const type = value.type || "application/octet-stream";
        parts.push(
          `${prefix}${field}"; filename="${escape(value.name)}"${CRLF}Content-Type: ${type}${CRLF}${CRLF}`,
        );
        parts.push(value, CRLF);
      }
    }
    parts.push(`--${boundary}--`);
    return new Blob(parts, { type: `multipart/form-data; boundary=${boundary}` });
  }

  /** `body` read as form data of `contentType`. */
  async decode(body: Blob | null, contentType: string | null): Promise<FormData> {
    if (contentType === null) throw new TypeError("Missing content type");
    const mime = this.natives.url.mime(contentType);
    if (mime === null) throw new TypeError("Invalid content type");
    if (mime.essence === "multipart/form-data") {
      if (mime.boundary === null) {
        throw new TypeError("Missing boundary parameter in mime type of multipart formdata.");
      }
      if (this.natives.run.kind() !== "action") {
        throw new Error(
          "Can't use formData() in queries and mutations. Please consider using an action. See https://docs.convex.dev/functions/actions for more details.",
        );
      }
      if (this.natives.run.importing()) {
        throw new Error("formData() unsupported at import time");
      }
      const bytes = new Uint8Array(await (body ?? new Blob()).arrayBuffer());
      const form = new FormData();
      for (const entry of this.natives.url.multipart(contentType, bytes)) {
        if (entry.file === null) {
          form.append(entry.name, entry.text);
        } else {
          const type = entry.file.contentType ?? undefined;
          form.append(entry.name, new Blob([entry.file.data], { type }), entry.file.fileName);
        }
      }
      return form;
    }
    if (mime.essence === "application/x-www-form-urlencoded") {
      const pairs = this.natives.url.pairs(await (body ?? new Blob()).text());
      const form = new FormData();
      for (const [key, value] of pairs) form.append(key, value);
      return form;
    }
    throw new TypeError("Body cannot be decoded as form data");
  }
}
