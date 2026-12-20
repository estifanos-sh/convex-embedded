// docs/spec/runtime/engine.yaml, Urls; docs/spec/runtime/engine.yaml, Gate
import { each, query } from "./lib.ts";

const parts = (url: URL) => ({
  href: url.href,
  origin: url.origin,
  protocol: url.protocol,
  username: url.username,
  password: url.password,
  host: url.host,
  hostname: url.hostname,
  port: url.port,
  pathname: url.pathname,
  search: url.search,
  hash: url.hash,
});

const parsed = (input: string, base?: string) => () => parts(new URL(input, base));

export const parsing = query(() =>
  each([
    parsed("https://user:pa%20ss@Example.COM:8080/a/../b/./c?x=1&y=2#frag"),
    parsed("http://example.com:80/"),
    parsed("https://example.com:443"),
    parsed("ws://example.com:80/"),
    parsed("wss://h:443/chat"),
    parsed("ftp://files.example.com:21/pub"),
    parsed("http://[::1]:3000/x"),
    parsed("http://[2001:db8::7]/"),
    parsed("http://192.168.0.1.:8/"),
    parsed("http://0x7f.1/"),
    parsed("http://münchen.de/straße"),
    parsed("http://xn--mnchen-3ya.de/"),
    parsed("file:///C:/dir/file.txt"),
    parsed("file://host/share"),
    parsed("data:text/plain,hello world"),
    parsed("blob:https://example.com/uuid"),
    parsed("mailto:someone@example.com?subject=hi"),
    parsed("javascript:alert(1)"),
    parsed("urn:isbn:0451450523"),
    parsed("custom://host:99/path?q#h"),
    parsed("  https://trim.example/  "),
    parsed("https://example.com/a b?c d#e f"),
    parsed("https://example.com/%7Euser/ü?ä=ö#ß"),
    parsed("https://example.com/?"),
    parsed("https://example.com/#"),
    parsed("HTTP://EXAMPLE.COM/PATH"),
    parsed("http:\\\\back\\slash\\path"),
    parsed("http:example.com/path"),
    parsed("https://example.com\t/\nx"),
    parsed("https://ex\u00e4mple.com/\ud800"),
  ]),
);

export const relative = query(() =>
  each([
    parsed("../c?d", "https://example.com/a/b/"),
    parsed("/root", "https://example.com/a/b?q#h"),
    parsed("?only", "https://example.com/a/b?q#h"),
    parsed("#only", "https://example.com/a/b?q#h"),
    parsed("//other.org/x", "https://example.com/a"),
    parsed("", "https://example.com/a?b#c"),
    parsed("http:rel", "http://example.com/a/b"),
    parsed("https:rel", "http://example.com/a/b"),
    parsed("x", "file:///C:/dir/file"),
    parsed("https://abs.example/", "not a url at all"),
    parsed("path", "data:text/plain,x"),
    () => parts(new URL("a/b", new URL("https://example.com/base/"))),
    () => parts(new URL(new URL("https://example.com/obj"))),
    () => parts(new URL({ toString: () => "https://example.com/coerced" } as unknown as string)),
    () => parts(new URL("x", null as unknown as string)),
    () => parts(new URL("https://example.com", undefined)),
  ]),
);

export const invalid = query(() =>
  each([
    () => new URL("not a url"),
    () => new URL(""),
    () => new URL("https://"),
    () => new URL("http://exa mple.com"),
    () => new URL("https://example.com:99999"),
    () => new URL("https://[::1/"),
    () => new URL("x", "also not a url"),
    () => new URL(undefined as unknown as string),
    () => new URL(null as unknown as string),
    () => new URL(42 as unknown as string),
    () => new (URL as unknown as new () => URL)().href,
  ]),
);

export const statics = query(() =>
  each([
    () => URL.canParse("https://example.com"),
    () => URL.canParse("nope"),
    () => URL.canParse("/x", "https://example.com"),
    () => URL.canParse("/x", "bad base"),
    () => URL.parse("https://example.com/p")?.href,
    () => URL.parse("nope"),
    () => URL.parse("q", "https://example.com/a/b")?.href,
    () => URL.canParse.length,
    () => URL.parse.length,
    () => URL.length,
    () => URLSearchParams.length,
  ]),
);

const after = (input: string, change: (url: URL) => void) => () => {
  const url = new URL(input);
  change(url);
  return parts(url);
};

export const setters = query(() =>
  each([
    after("https://example.com/a#old", (u) => (u.hash = "new")),
    after("https://example.com/a#old", (u) => (u.hash = "#with")),
    after("https://example.com/a#old", (u) => (u.hash = "")),
    after("https://example.com/a#old", (u) => (u.hash = "#")),
    after("https://example.com/a", (u) => (u.hash = "a b<c>")),
    after("https://example.com/a", (u) => (u.host = "other.org:8080")),
    after("https://example.com:81/a", (u) => (u.host = "other.org")),
    after("https://example.com/a", (u) => (u.host = "")),
    after("https://example.com/a", (u) => (u.host = "bad host")),
    after("mailto:x@y", (u) => (u.host = "host")),
    after("https://example.com/a", (u) => (u.hostname = "other.org")),
    after("https://example.com:81/a", (u) => (u.hostname = "other.org")),
    after("https://example.com/a", (u) => (u.hostname = "")),
    after("https://example.com/a", (u) => (u.hostname = "bad host")),
    after("mailto:x@y", (u) => (u.hostname = "host")),
    after("https://example.com/a", (u) => (u.href = "http://next.example/b?c")),
    after("https://example.com/a", (u) => (u.href = "not valid")),
    after("https://example.com/a", (u) => (u.password = "secret")),
    after("https://user:pw@example.com/a", (u) => (u.password = "")),
    after("https://example.com/a", (u) => (u.password = "p@ss:w/rd")),
    after("mailto:x@y", (u) => (u.password = "p")),
    after("https://example.com/a", (u) => (u.username = "me")),
    after("https://me@example.com/a", (u) => (u.username = "")),
    after("https://example.com/a", (u) => (u.username = "a b@c")),
    after("https://example.com/a", (u) => (u.protocol = "http")),
    after("https://example.com/a", (u) => (u.protocol = "http:")),
    after("https://example.com/a", (u) => (u.protocol = "ftp:")),
    after("https://example.com/a", (u) => (u.protocol = "custom")),
    after("https://example.com/a", (u) => (u.protocol = "1bad")),
    after("custom://host/a", (u) => (u.protocol = "https")),
    after("https://example.com/a", (u) => (u.port = "8443")),
    after("https://example.com:8443/a", (u) => (u.port = "443")),
    after("https://example.com:8443/a", (u) => (u.port = "")),
    after("https://example.com/a", (u) => (u.port = "abc")),
    after("https://example.com/a", (u) => (u.port = "99999")),
    after("https://example.com/a", (u) => (u.port = "12ab")),
    after("https://example.com/a", (u) => (u.pathname = "/x/y z")),
    after("https://example.com/a", (u) => (u.pathname = "no-slash")),
    after("https://example.com/a", (u) => (u.pathname = "")),
    after("https://example.com/a", (u) => (u.pathname = "/../..//x/./y")),
    after("mailto:x@y", (u) => (u.pathname = "z@w")),
    after("https://example.com/a?old", (u) => (u.search = "new=1")),
    after("https://example.com/a?old", (u) => (u.search = "?q=a b&r=ü")),
    after("https://example.com/a?old#h", (u) => (u.search = "")),
    after("https://example.com/a?old", (u) => (u.search = "?")),
    after("https://example.com/a", (u) => (u.hash = "#")),
    after("https://example.com/a", (u) => (u.pathname = "\ud800")),
    after("https://example.com/a", (u) => (u.hash = Symbol("s") as unknown as string)),
  ]),
);

export const nonStringSetters = query(() =>
  each([
    after("https://example.com/a", (u) => (u.port = 8080 as unknown as string)),
    after("https://example.com/a", (u) => (u.pathname = 5 as unknown as string)),
    after("https://example.com/a", (u) => (u.hostname = null as unknown as string)),
    after("https://example.com/a", (u) => (u.username = 7 as unknown as string)),
    after("https://example.com/a", (u) => (u.password = undefined as unknown as string)),
    after(
      "https://example.com/a",
      (u) => (u.href = new URL("https://b.example/") as unknown as string),
    ),
  ]),
);

export const searchParamsInterplay = query(() => {
  const url = new URL("https://example.com/p?a=1&b=2#h");
  const params = url.searchParams;
  const log: unknown[] = [params === url.searchParams];
  params.append("c", "3 4");
  log.push(url.href);
  params.set("a", "x&y");
  log.push(url.href);
  params.delete("b");
  log.push(url.href, url.search);
  url.search = "?z=9&z=8";
  log.push(params.getAll("z"), params === url.searchParams, [...params]);
  url.hash = "nh";
  log.push([...params]);
  params.delete("z");
  log.push(url.href, url.search);
  params.sort();
  log.push(url.href);
  url.href = "https://example.com/?m=1";
  log.push([...params], params === url.searchParams);
  url.search = "??lead=1";
  log.push([...params], url.search);
  return log;
});

export const emptyQueryRemoval = query(() =>
  each([
    () => {
      const url = new URL("https://example.com/?a=1");
      url.searchParams.delete("a");
      return url.href;
    },
    () => {
      const url = new URL("https://example.com/?a=1");
      url.searchParams.delete("missing");
      return url.href;
    },
    () => {
      const url = new URL("https://example.com/?");
      url.searchParams.sort();
      return url.href;
    },
    () => {
      const url = new URL("https://example.com/");
      url.searchParams.append("k", "");
      return url.href;
    },
    () => {
      const url = new URL("https://example.com/??x=1");
      return [[...url.searchParams], url.search];
    },
  ]),
);

export const paramsConstruction = query(() =>
  each([
    () => [...new URLSearchParams()],
    () => [...new URLSearchParams("")],
    () => [...new URLSearchParams("?a=1&b=2&a=3")],
    () => [...new URLSearchParams("??a=1")],
    () => [...new URLSearchParams("a=b=c&&d&=e&f=")],
    () => [...new URLSearchParams("a+b=c+d&%41=%2B&bad=%zz&u=%F0%9F%98%80")],
    () => [...new URLSearchParams([["x", "1"], ["y", 2] as unknown as [string, string]])],
    () => [...new URLSearchParams([["x", "1", "extra"]] as unknown as [string, string][])],
    () => [...new URLSearchParams([["x"]] as unknown as [string, string][])],
    () => [...new URLSearchParams(["ab"] as unknown as [string, string][])],
    () => [...new URLSearchParams([null] as unknown as [string, string][])],
    () => [...new URLSearchParams([undefined] as unknown as [string, string][])],
    () => [...new URLSearchParams([5] as unknown as [string, string][])],
    () => [...new URLSearchParams([{}] as unknown as [string, string][])],
    () => [...new URLSearchParams([new Set(["s", "t"])] as unknown as [string, string][])],
    () => [...new URLSearchParams(true as unknown as string)],
    () => [...new URLSearchParams({ [Symbol("k")]: "v" } as unknown as Record<string, string>)],
    () => {
      const order: string[] = [];
      const source = {
        *[Symbol.iterator]() {
          try {
            yield ["a", "1"];
            yield ["b"];
          } finally {
            order.push("closed");
          }
        },
      };
      try {
        new URLSearchParams(source as unknown as [string, string][]);
      } catch (error) {
        order.push(String(error));
      }
      return order;
    },
    () => [
      ...new URLSearchParams({ a: "1", b: 2, c: undefined } as unknown as Record<string, string>),
    ],
    () => [...new URLSearchParams(new URLSearchParams("q=1&q=2"))],
    () => [...new URLSearchParams(new Map([["m", "1"]]) as unknown as Record<string, string>)],
    () => [...new URLSearchParams(42 as unknown as string)],
    () => [...new URLSearchParams(null as unknown as string)],
    () => [...new URLSearchParams(Object.create({ inherited: "yes" }) as Record<string, string>)],
    () => [...new URLSearchParams("a=\ud800")],
  ]),
);

export const paramsMethods = query(() => {
  const params = new URLSearchParams("a=1&b=2&a=3&1=one");
  const seen: unknown[] = [];
  params.forEach((value, key, parent) => seen.push([value, key, parent === params]));
  return [
    params.get("a"),
    params.get("missing"),
    params.get(1 as unknown as string),
    params.getAll("a"),
    params.getAll(1 as unknown as string),
    params.has("b"),
    params.has(1 as unknown as string),
    params.has("zz"),
    [...params.keys()],
    [...params.values()],
    [...params.entries()],
    seen,
    params.toString(),
    String(params),
    JSON.stringify(params),
    JSON.stringify({ params }),
    (() => {
      params.set("a", "only");
      return params.toString();
    })(),
    (() => {
      params.set("new", "n");
      return params.toString();
    })(),
    (() => {
      params.delete("b");
      return params.toString();
    })(),
    (() => {
      params.append(null as unknown as string, undefined as unknown as string);
      return params.toString();
    })(),
    (params as unknown as { size?: number }).size,
    params.has("a", "only"),
    params.has("a", "nope"),
    (() => {
      params.append("dup", "1");
      params.append("dup", "2");
      params.delete("dup", "1");
      return params.getAll("dup");
    })(),
  ];
});

export const paramsSerialize = query(() =>
  each([
    () => new URLSearchParams([["a b", "c d"]]).toString(),
    () => new URLSearchParams([["sym", "!'()*~-._"]]).toString(),
    () => new URLSearchParams([["u", "ü€😀"]]).toString(),
    () => new URLSearchParams([["eq", "a=b&c"]]).toString(),
    () => new URLSearchParams([["nl", "line\nbreak\r\t"]]).toString(),
    () => new URLSearchParams([["lone", "\ud800x"]]).toString(),
    () => new URLSearchParams([["", ""]]).toString(),
    () => new URLSearchParams([["plus", "+"]]).toString(),
  ]),
);

export const paramsSort = query(() =>
  each([
    () => {
      const params = new URLSearchParams("z=1&a=2&m=3&a=1");
      params.sort();
      return params.toString();
    },
    () => {
      const params = new URLSearchParams("b=1&B=2&a=3&A=4&_=5&1=6");
      params.sort();
      return [...params.keys()];
    },
  ]),
);

export const iteratorsSnapshot = query(() => {
  const params = new URLSearchParams("a=1");
  const entries = params.entries();
  const keys = params.keys();
  params.append("b", "2");
  const first = [...entries];
  const firstKeys = [...keys];
  const live = params[Symbol.iterator]();
  params.delete("a");
  return [first, firstKeys, [...live], [...params]];
});

export const iterators = query(() => {
  const params = new URLSearchParams("a=1&b=2");
  const iterator = params.entries();
  const proto: object = Object.getPrototypeOf(iterator);
  return {
    tag: Object.prototype.toString.call(iterator),
    keys: Reflect.ownKeys(proto).map(String),
    next: Object.getOwnPropertyDescriptor(proto, "next")?.enumerable,
    self: iterator[Symbol.iterator]() === iterator,
    inherits:
      Object.getPrototypeOf(proto) ===
      Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]())),
    name: (proto.constructor as { name?: string }).name,
    sameObject: params.keys() === params.keys(),
    first: iterator.next(),
    live: (() => {
      params.append("c", "3");
      return [...iterator];
    })(),
    after: iterator.next(),
  };
});

export const shape = query(() => {
  const url = new URL("https://example.com/?a=1");
  const params = url.searchParams;
  const tag = (value: object) => Object.prototype.toString.call(value);
  return {
    urlKeys: Reflect.ownKeys(url).map(String),
    paramsKeys: Reflect.ownKeys(params).map(String),
    standaloneKeys: Reflect.ownKeys(new URLSearchParams("x=1")).map(String),
    urlProto: Object.getOwnPropertyNames(URL.prototype),
    paramsProto: Reflect.ownKeys(URLSearchParams.prototype).map(String),
    urlStatics: Object.getOwnPropertyNames(URL),
    tags: [tag(url), tag(params)],
    tagDescriptor: Object.getOwnPropertyDescriptor(URL.prototype, Symbol.toStringTag),
    names: [URL.name, URLSearchParams.name],
    json: JSON.stringify(url),
    jsonNested: JSON.stringify({ url }),
    string: String(url),
    concat: `${url}`,
    instance: [url instanceof URL, params instanceof URLSearchParams],
    globals: ["URL", "URLSearchParams"].map((name) => {
      const descriptor = Object.getOwnPropertyDescriptor(globalThis, name);
      return [descriptor?.writable, descriptor?.enumerable, descriptor?.configurable];
    }),
    hrefDescriptor: Object.keys(Object.getOwnPropertyDescriptor(URL.prototype, "href") ?? {}),
    enumerable: Object.keys(url),
  };
});

export const inspect = query(() => {
  const url = new URL("https://u:p@example.com:8080/pa'th?q=1#h");
  const view = (value: object) => (value as unknown as { inspect(): string }).inspect();
  return [
    view(url),
    view(url.searchParams),
    view(new URLSearchParams()),
    view(new URLSearchParams([["it's", "a\\b\n\u0001"]])),
  ];
});

export const subclass = query(() => {
  class Mine extends URL {
    extra = 1;
  }
  const mine = new Mine("https://example.com/x");
  return [
    mine.href,
    mine instanceof URL,
    (mine as unknown as { inspect(): string }).inspect(),
    Object.keys(mine),
  ];
});

export const setHost = query(() => {
  const url = new URL("https://example.com/");
  url.host = "other.org";
  return url.href;
});

export const setHostCaught = query(() =>
  each([
    () => {
      const url = new URL("https://example.com/");
      url.host = "other.org";
      return url.href;
    },
  ]),
);

export const getters = query(() =>
  each([
    () => Object.getOwnPropertyDescriptor(URL.prototype, "href")?.get?.call({}),
    () => URLSearchParams.prototype.toString.call({}),
  ]),
);
