// The spec's content mapper (TypeScript 7.1 `contentMappers`, protocol version 1): a spec file
// (`docs/spec/<topic>/<file>.yaml` or `.md`) reaches the compiler as a module exporting each rule
// as a `unique symbol`, documented by the rule's text and mapped to its id, and re-exporting the
// rules a YAML rule follows `from`, each mapped to its name; a source file of another language
// (`.rs`) as the re-exports of the rules its comments cite, each mapped to its citation. A rule
// renamed or deleted fails `tsc` at every import, citation and `from` of it.
import { resolve } from "node:path";
import { stdin, stdout } from "node:process";
import { Citations, Spec, type Mapped } from "./spec.ts";

interface Request {
  readonly id?: number | string;
  readonly method: string;
  readonly params?: { readonly content?: string; readonly fileName?: string };
}

class Server {
  private buffer = Buffer.alloc(0);
  private readonly root = resolve(import.meta.dirname, "../..");

  read(chunk: Buffer): void {
    this.buffer = Buffer.concat([this.buffer, chunk]);
    for (;;) {
      const end = this.buffer.indexOf("\r\n\r\n");
      if (end < 0) return;
      const length = Number(
        /Content-Length: *(\d+)/i.exec(this.buffer.subarray(0, end).toString())?.[1],
      );
      if (this.buffer.length < end + 4 + length) return;
      const body = this.buffer.subarray(end + 4, end + 4 + length).toString();
      this.buffer = this.buffer.subarray(end + 4 + length);
      const request: Request = JSON.parse(body);
      if (request.id !== undefined) this.write(request.id, this.answer(request));
    }
  }

  private answer(request: Request): unknown {
    switch (request.method) {
      case "initialize":
        return { protocolVersion: 1, positionEncoding: "utf-16", diagnosticSource: "spec" };
      case "openProject":
        return {};
      case "transform":
        return {
          ...this.transform(request.params?.fileName ?? "", request.params?.content ?? ""),
          extension: ".ts",
        };
      default:
        return null;
    }
  }

  private transform(fileName: string, content: string): Mapped {
    return fileName.endsWith(".md") || fileName.endsWith(".yaml")
      ? Spec.decode(fileName, content).map(fileName, this.root)
      : new Citations(content).map(fileName, this.root);
  }

  private write(id: number | string, result: unknown): void {
    const body = JSON.stringify({ jsonrpc: "2.0", id, result });
    stdout.write(`Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`);
  }
}

const server = new Server();
stdin.on("data", (chunk: Buffer) => server.read(chunk));
