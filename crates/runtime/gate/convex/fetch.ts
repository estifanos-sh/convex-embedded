// docs/spec/runtime/engine.yaml, Gate
import { action, each, mutation, query } from "./lib.ts";

const pairs = (headers: Headers): string[][] => [...headers].map(([name, value]) => [name, value]);
const fields = (form: unknown): [string, FormDataEntryValue][] => [
  ...(form as unknown as Iterable<[string, FormDataEntryValue]>),
];
const GET_WITH_BODY: RequestInit = { method: "GET", body: "x" };
const HEAD_WITH_BODY: RequestInit = { method: "HEAD", body: "x" };
const OVERRIDE: RequestInit = { body: "override", headers: { a: "b" } };

export const headers = query(() =>
  each([
    () => {
      const headers = new Headers({ "Content-Type": "text/plain", "X-A": "1" });
      headers.append("x-a", "2");
      headers.append("Set-Cookie", "a=1");
      headers.append("set-cookie", "b=2");
      return [
        pairs(headers),
        headers.get("X-A"),
        headers.get("missing"),
        headers.has("content-type"),
        headers.getSetCookie(),
        [...headers.keys()],
        [...headers.values()],
        [...headers.entries()].length,
        Object.keys(headers),
        String(headers),
        JSON.stringify(headers),
      ];
    },
    () => {
      const headers = new Headers([
        ["b", "2"],
        ["a", "1"],
        ["b", "3"],
      ]);
      headers.set("B", "9");
      headers.delete("a");
      return pairs(headers);
    },
    () => pairs(new Headers(new Headers({ k: "v" }))),
    () => pairs(new Headers({ num: 1, nul: null, und: undefined } as unknown as HeadersInit)),
    () => pairs(new Headers([["n", 5]] as unknown as HeadersInit)),
    () => pairs(new Headers("ab" as unknown as HeadersInit)),
    () => pairs(new Headers(null as unknown as HeadersInit)),
    () => pairs(new Headers({ "  spaced ": "x" } as HeadersInit)),
    () => pairs(new Headers({ k: " padded  " })),
    () => new Headers([["a"]] as unknown as HeadersInit),
    () => new Headers([["a", "b", "c"]] as unknown as HeadersInit),
    () => new Headers({ "bad name": "x" }),
    () => new Headers().get("bad name"),
    () => new Headers().append("", "x"),
    () => new Headers().has("é"),
    () => new Headers().delete("a:b"),
    () => new Headers().set("(x)", "y"),
    () => pairs(new Headers({ "a!#$%&'*+-.^_`|~9": "ok" })),
    () => {
      const headers = new Headers({ a: "1" });
      const seen: unknown[] = [];
      headers.forEach(function (this: unknown, value, key, parent) {
        seen.push([value, key, parent === headers, this === undefined]);
      });
      return seen;
    },
    () => {
      const headers = new Headers({ a: "1" });
      const iterator = headers[Symbol.iterator]();
      headers.append("b", "2");
      return [...iterator];
    },
    () => [
      Object.getOwnPropertyNames(Headers.prototype),
      Object.prototype.toString.call(new Headers()),
    ],
    () => (new Headers({ a: "1", b: "2" }) as unknown as { inspect(): string }).inspect(),
  ]),
);

export const headerNames = query(() =>
  each([
    () => pairs(new Headers({ 1: "one" } as unknown as HeadersInit)),
    () => new Headers().append(1 as unknown as string, "x"),
    () => new Headers().get(undefined as unknown as string),
    ...[true, null, {}, [], Symbol("s"), BigInt(2), () => 1, 1.5, new String("s"), NaN].map(
      (name) => () => new Headers().has(name as unknown as string),
    ),
  ]),
);

export const requests = query(() =>
  each([
    () => {
      const request = new Request("https://Example.com/a/../b?q=1#frag");
      return [
        request.url,
        request.method,
        pairs(request.headers),
        request.body,
        request.bodyUsed,
        request.signal instanceof AbortSignal,
        request.signal.aborted,
        Object.keys(request),
        JSON.stringify(request),
        String(request),
        Object.getOwnPropertySymbols(request).map(String),
      ];
    },
    () => new Request(new URL("https://example.com/x")).url,
    () => new Request({ toString: () => "https://example.com/obj" } as unknown as string).url,
    () => new Request(undefined as unknown as string),
    () => new Request("/relative"),
    () => new Request("ftp://example.com/"),
    () => new Request("data:text/plain,hi"),
    () => new Request("not a url"),
    () =>
      ["get", "post", "Patch", "options", "head", "delete", "put", "brew", "connect"].map(
        (method) => new Request("https://e.com", { method }).method,
      ),
    () => new Request("https://e.com", { method: 5 as unknown as string }).method,
    () => new Request("https://e.com", GET_WITH_BODY),
    () => new Request("https://e.com", HEAD_WITH_BODY),
    () => new Request("https://e.com", { body: null }).body,
    async () => {
      const request = new Request("https://e.com", { method: "POST", body: "hello" });
      return [
        pairs(request.headers),
        request.body instanceof ReadableStream,
        await request.text(),
        request.bodyUsed,
      ];
    },
    async () => {
      const request = new Request("https://e.com", {
        method: "POST",
        body: "{}",
        headers: { "content-type": "application/json" },
      });
      return [pairs(request.headers), await request.json()];
    },
    async () => {
      const request = new Request("https://e.com", {
        method: "POST",
        body: new URLSearchParams({ a: "1 2", b: "&" }),
      });
      return [pairs(request.headers), await request.text()];
    },
    async () => {
      const request = new Request("https://e.com", {
        method: "PUT",
        body: new Blob(["xy"], { type: "Image/PNG" }),
      });
      return [pairs(request.headers), [...new Uint8Array(await request.arrayBuffer())]];
    },
    async () => {
      const request = new Request("https://e.com", {
        method: "POST",
        body: new Uint8Array([1, 2, 3]),
      });
      const blob = await request.blob();
      return [pairs(request.headers), blob.size, blob.type];
    },
    async () => {
      const request = new Request("https://e.com", {
        method: "POST",
        body: 42 as unknown as string,
      });
      return [pairs(request.headers), await request.text()];
    },
    async () => {
      const request = new Request("https://e.com", { method: "POST", body: "once" });
      await request.text();
      return await request.text();
    },
    async () => {
      const request = new Request("https://e.com");
      return [await request.text(), await request.text(), request.bodyUsed];
    },
  ]),
);

export const requestInterplay = query(() =>
  each([
    async () => {
      const original = new Request("https://e.com/a", {
        method: "POST",
        body: "payload",
        headers: { "x-k": "v" },
      });
      const copy = new Request(original);
      return [copy.url, copy.method, pairs(copy.headers), original.bodyUsed, await copy.text()];
    },
    async () => {
      const original = new Request("https://e.com/a", { method: "POST", body: "payload" });
      await original.text();
      return new Request(original);
    },
    async () => {
      const original = new Request("https://e.com/a", { method: "POST", body: "payload" });
      const copy = new Request(original, OVERRIDE);
      return [original.bodyUsed, pairs(copy.headers), await copy.text(), await original.text()];
    },
    async () => {
      const original = new Request("https://e.com/a", { method: "POST", body: "twice" });
      const cloned = original.clone();
      return [await original.text(), await cloned.text(), cloned.method, pairs(cloned.headers)];
    },
    () => {
      const controller = new AbortController();
      const request = new Request("https://e.com", { signal: controller.signal });
      controller.abort();
      return [
        request.signal === controller.signal,
        request.signal.aborted,
        request.clone().signal.aborted,
      ];
    },
    () =>
      [
        "destination",
        "referrer",
        "mode",
        "credentials",
        "cache",
        "redirect",
        "integrity",
        "keepalive",
        "duplex",
      ].map((name) => name in Request.prototype),
    () => Object.getOwnPropertyNames(Request.prototype),
    () =>
      (
        new Request("https://e.com/i", { headers: { a: "1" } }) as unknown as { inspect(): string }
      ).inspect(),
  ]),
);

export const requestModes = query(() =>
  each([
    () => {
      const request = new Request("https://e.com");
      return [request.redirect, request.referrer, request.keepalive];
    },
    () => {
      const request = new Request("https://e.com", {
        redirect: "manual",
        referrer: "https://r.example/p?q",
        keepalive: true,
      });
      const copy = new Request(request);
      const cloned = request.clone();
      return [
        [request.redirect, request.referrer, request.keepalive],
        [copy.redirect, copy.referrer, copy.keepalive],
        [cloned.redirect, cloned.referrer, cloned.keepalive],
        new Request(request, { method: "GET" }).referrer,
      ];
    },
    () => new Request("https://e.com", { referrer: "" }).referrer,
    () => new Request("https://e.com", { referrer: "about:client" }).referrer,
    () => new Request("https://e.com", { referrer: "not a url" }).referrer,
    () => Reflect.construct(Request, ["https://e.com", { redirect: "sideways" }]).redirect,
    () => new Request("https://e.com", { method: "patch" }).method,
    () =>
      new Request("https://e.com", {
        method: "POST",
        keepalive: true,
        body: new ReadableStream(),
      }).keepalive,
    () => {
      try {
        return Reflect.get(Request.prototype, "redirect", {});
      } catch (error) {
        return error instanceof TypeError;
      }
    },
  ]),
);

export const requestUnimplemented = query(() => each([() => new Request("https://e.com").mode]));

export const responses = query(() =>
  each([
    async () => {
      const response = new Response("body text");
      return [
        response.status,
        response.statusText,
        response.ok,
        response.url,
        response.type,
        response.redirected,
        pairs(response.headers),
        response.bodyUsed,
        await response.text(),
        response.bodyUsed,
        Object.keys(response),
        JSON.stringify(response),
        String(response),
      ];
    },
    () => {
      const response = new Response();
      return [response.status, response.body, response.ok, pairs(response.headers)];
    },
    () =>
      [200, 204, 299, 300, 404, 599, "201", "2e2"].map(
        (status) => new Response(null, { status } as ResponseInit).status,
      ),
    () => new Response(null, { status: 199 }),
    () => new Response(null, { status: 600 }),
    () => new Response(null, { status: 200.5 }),
    () => new Response(null, { status: "abc" as unknown as number }),
    () => new Response(null, { status: null as unknown as number }),
    () => new Response(null, { statusText: 5 as unknown as string }).statusText,
    () => new Response(null, { url: "https://x" } as ResponseInit).url,
    async () => {
      const response = Response.json({ a: [1, "two"] }, { status: 201, headers: { "x-k": "v" } });
      return [response.status, pairs(response.headers), await response.json()];
    },
    () => Response.json(undefined),
    () => Response.json(BigInt(1)),
    () => {
      const cycle: Record<string, unknown> = {};
      cycle.self = cycle;
      return Response.json(cycle);
    },
    () => {
      const response = Response.redirect("https://e.com/next", 301);
      return [response.status, pairs(response.headers), response.body];
    },
    () => [
      Response.redirect(new URL("https://e.com/u")).status,
      Response.redirect("x").headers.get("location"),
    ],
    () => Response.redirect("https://e.com", 200).status,
    () => {
      const response = Response.error();
      return [response.status, response.type, response.ok];
    },
    async () => {
      const response = new Response(new Blob(["b"], { type: "a/b" }));
      return [pairs(response.headers), await response.text()];
    },
    async () => {
      const response = new Response(new URLSearchParams("a=1&b=2"));
      return [pairs(response.headers), await response.text()];
    },
    async () => {
      const response = new Response("x", { headers: { "content-type": "custom/type" } });
      const blob = await response.blob();
      return [blob.type, blob.size];
    },
    async () => {
      const response = new Response("x", { headers: { "content-length": "10" } });
      const blob = await response.blob();
      return [blob.size, pairs(response.headers)];
    },
    async () => {
      const stream = new ReadableStream({
        start(controller) {
          controller.enqueue(new TextEncoder().encode("st"));
          controller.enqueue(new TextEncoder().encode("ream"));
          controller.close();
        },
      });
      const response = new Response(stream);
      return [response.body === stream, pairs(response.headers), await response.text()];
    },
    async () => {
      const response = new Response("cloned", {
        status: 202,
        statusText: "Accepted",
        headers: { a: "1" },
      });
      const copy = response.clone();
      return [
        await response.text(),
        await copy.text(),
        copy.status,
        copy.statusText,
        pairs(copy.headers),
      ];
    },
    async () => {
      const response = new Response("used");
      await response.arrayBuffer();
      return await response.blob();
    },
    async () => new Response("{bad").json(),
    () => [
      Object.getOwnPropertyNames(Response.prototype),
      Object.getOwnPropertyNames(Response).sort(),
    ],
    () => (new Response("x", { status: 201 }) as unknown as { inspect(): string }).inspect(),
  ]),
);

export const forms = query(() =>
  each([
    async () => {
      const form = new FormData();
      form.append("field", "va\nlue");
      form.append('na"me', "x");
      form.append("upload", new Blob(["file body"], { type: "text/x" }), 'f"n.txt');
      const response = new Response(form);
      const type = response.headers.get("content-type") ?? "";
      const boundary = type.slice(type.indexOf("boundary=") + 9);
      const text = await response.text();
      return [
        type.startsWith("multipart/form-data; boundary="),
        boundary.length,
        text.split(boundary),
      ];
    },
    async () => {
      const response = new Response("a=1&b=%20x&a=+3", {
        headers: { "content-type": "application/x-www-form-urlencoded" },
      });
      return fields(await response.formData());
    },
    async () => {
      const response = new Response("?a=1", {
        headers: { "content-type": "application/x-www-form-urlencoded; charset=utf-8" },
      });
      return fields(await response.formData());
    },
    async () => new Response("a=1").formData(),
    async () => new Response("a=1", { headers: { "content-type": "text/plain" } }).formData(),
    async () => new Response("a=1", { headers: { "content-type": "not a mime" } }).formData(),
    async () =>
      new Response("a=1", { headers: { "content-type": "multipart/form-data" } }).formData(),
    async () => new Response(null).formData(),
  ]),
);

export const multipartInQuery = query(() =>
  each([
    async () =>
      new Response("--b\r\n\r\n--b--", {
        headers: { "content-type": "multipart/form-data; boundary=b" },
      }).formData(),
  ]),
);

const MULTIPART = [
  "--XyZ",
  'Content-Disposition: form-data; name="text"',
  "",
  "hello",
  "--XyZ",
  'Content-Disposition: form-data; name="file"; filename="a.txt"',
  "Content-Type: text/plain",
  "",
  "file contents",
  "--XyZ",
  'Content-Disposition: form-data; name="bare"; filename="b.bin"',
  "",
  "raw",
  "--XyZ--",
  "",
].join("\r\n");

export const multipartInAction = action(() =>
  each([
    async () => {
      const response = new Response(MULTIPART, {
        headers: { "content-type": "multipart/form-data; boundary=XyZ" },
      });
      const form = await response.formData();
      const out: unknown[] = [];
      for (const [key, value] of fields(form)) {
        out.push(
          typeof value === "string"
            ? [key, value]
            : [key, value.name, value.type, value.size, await value.text()],
        );
      }
      return out;
    },
    async () => {
      const form = new FormData();
      form.append("x", "1");
      form.append("f", new File(["contents"], "name.txt", { type: "text/plain" }));
      const parsed = await new Request("https://e.com", { method: "POST", body: form }).formData();
      return fields(parsed).map(([key, value]) =>
        typeof value === "string" ? [key, value] : [key, value.name, value.type],
      );
    },
    async () =>
      new Response("garbage", {
        headers: { "content-type": "multipart/form-data; boundary=XyZ" },
      }).formData(),
  ]),
);

export const fetchRefused = query(() =>
  each([
    () => fetch("https://example.com"),
    () => fetch("https://example.com/path?token=secret#hash"),
    () => fetch(new URL("https://example.com/u")),
    () => fetch(new Request("https://example.com/r", { method: "POST", body: "x" })),
    () => fetch("ftp://example.com"),
    () => fetch("nope"),
    () => fetch(undefined as unknown as string),
    () => [typeof fetch, fetch.name, fetch.length],
  ]),
);

export const fetchRefusedInMutation = mutation(() =>
  each([() => fetch("https://example.com/m", { method: "POST" })]),
);

// docs/spec/runtime/engine.yaml, Gate
export const fetchNetwork = action(() =>
  each([
    async () => {
      const response = await fetch("https://example.com/");
      const text = await response.text();
      return [
        response.status,
        response.statusText,
        response.ok,
        response.type,
        response.redirected,
        response.url,
        response.headers.get("content-type"),
        text.includes("Example Domain"),
        response.bodyUsed,
        response.body instanceof ReadableStream,
        String(response),
      ];
    },
    async () => {
      const response = await fetch(
        new Request("https://example.com/?q=1", { headers: { accept: "text/html" } }),
      );
      return [response.status, response.url, (await response.arrayBuffer()).byteLength > 0];
    },
    async () => {
      const response = await fetch("https://example.com/", { method: "POST", body: "payload" });
      return [response.status, response.ok];
    },
    async () => {
      const response = await fetch("https://example.com/", { redirect: "manual" });
      const copy = response.clone();
      return [response.status, (await copy.text()).length === (await response.text()).length];
    },
    () => fetch("https://example.com/", GET_WITH_BODY),
    () => fetch("mailto:someone@example.com"),
  ]),
);
