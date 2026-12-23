import { readFile } from "node:fs/promises";
import { createServer, type Server } from "node:http";
import { extname, join, normalize } from "node:path";

const TYPES: Record<string, string> = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
};

const INDEX = '<!doctype html><meta charset="utf-8"><script type="module" src="/page.js"></script>';

/**
 * A browser device's origin: the built page (`page.js`) and what it loads from `page`, and under
 * `/module/` the browser module its worker instantiates, from `module`.
 */
export class Origin {
  private readonly server: Server;
  readonly url: string;

  private constructor(server: Server, url: string) {
    this.server = server;
    this.url = url;
  }

  static async open(page: string, module: string): Promise<Origin> {
    const server = createServer((request, response) => {
      const path = (request.url ?? "/").split("?")[0] ?? "/";
      if (path === "/") {
        response.setHeader("Content-Type", "text/html");
        response.end(INDEX);
        return;
      }
      const [root, rest] = path.startsWith("/module/")
        ? [normalize(module), path.slice("/module".length)]
        : [normalize(page), path];
      const file = normalize(join(root, rest));
      if (!file.startsWith(root)) {
        response.statusCode = 404;
        response.end();
        return;
      }
      readFile(file).then(
        (body) => {
          response.setHeader("Content-Type", TYPES[extname(file)] ?? "application/octet-stream");
          response.end(body);
        },
        () => {
          response.statusCode = 404;
          response.end();
        },
      );
    });
    await new Promise<void>((listening) => server.listen(0, "127.0.0.1", listening));
    const address = server.address();
    if (typeof address !== "object" || address === null)
      throw new Error("the browser devices' page server has no port");
    return new Origin(server, `http://127.0.0.1:${address.port}/`);
  }

  close(): void {
    this.server.close();
  }
}
