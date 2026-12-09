// node demos/notes/swift/Probe/drive.ts <simulator> <ProbeEmbedded.app|ProbePlain.app> <url> <open|write|remote|drain|late> [--fresh]
import { spawn, spawnSync } from "node:child_process";
import { request } from "node:https";
import { createServer, type IncomingMessage } from "node:http";
import type { Socket } from "node:net";
import { basename } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

const [simulator, app, url, step, ...flags] = process.argv.slice(2);
const flavor = { "ProbeEmbedded.app": "embedded", "ProbePlain.app": "plain" }[basename(app ?? "")];
if (
  simulator === undefined ||
  app === undefined ||
  flavor === undefined ||
  url === undefined ||
  step === undefined
)
  throw new Error(
    "usage: drive.ts <simulator> <ProbeEmbedded.app|ProbePlain.app> <url> <step> [--fresh]",
  );
const bundle = `dev.convex.embedded.probe.${flavor}`;
const target = new URL(url);
const editTitle = makeFunctionReference<"mutation">("documents:editTitle");

const simctl = (...args: string[]): void => {
  spawnSync("xcrun", ["simctl", ...args], { stdio: "ignore" });
};

const held = new Set<Socket>();

type Drain =
  | { kind: "open" }
  | { kind: "cut" }
  | { kind: "queued"; opened: number }
  | { kind: "online"; opened: number; online: number };

class Run {
  drain: Drain = { kind: "open" };
  remoteId: string | undefined;
  #buffered = "";

  lines(chunk: string): string[] {
    const lines = (this.#buffered + chunk).split("\n");
    this.#buffered = lines.pop() ?? "";
    return lines;
  }

  get opened(): number {
    return this.drain.kind === "queued" || this.drain.kind === "online" ? this.drain.opened : 0;
  }

  get online(): number {
    return this.drain.kind === "online" ? this.drain.online : 0;
  }
}
const run = new Run();
const proxy = createServer((incoming, outgoing) => {
  const forwarded = request(
    {
      host: target.host,
      path: incoming.url,
      method: incoming.method,
      headers: { ...incoming.headers, host: target.host },
    },
    (answer) => {
      outgoing.writeHead(answer.statusCode ?? 502, answer.headers);
      answer.pipe(outgoing);
    },
  );
  incoming.pipe(forwarded);
});
proxy.on("connection", (socket: Socket) => {
  const { drain } = run;
  if (drain.kind === "cut") return socket.destroy();
  if (drain.kind === "queued" && step === "drain")
    run.drain = { kind: "online", opened: drain.opened, online: Date.now() };
  held.add(socket);
  socket.on("close", () => held.delete(socket));
});
proxy.on("upgrade", (incoming: IncomingMessage, socket: Socket, head: Buffer) => {
  const upstream = request({
    host: target.host,
    path: incoming.url,
    method: "GET",
    headers: { ...incoming.headers, host: target.host },
  });
  upstream.on("upgrade", (answer, remote, rest) => {
    const lines = [`HTTP/1.1 101 Switching Protocols`];
    for (let index = 0; index < answer.rawHeaders.length; index += 2)
      lines.push(`${answer.rawHeaders[index]}: ${answer.rawHeaders[index + 1]}`);
    socket.write(`${lines.join("\r\n")}\r\n\r\n`);
    if (rest.length > 0) socket.write(rest);
    if (head.length > 0) remote.write(head);
    held.add(remote);
    remote.on("close", () => {
      held.delete(remote);
      socket.destroy();
    });
    socket.on("close", () => remote.destroy());
    remote.pipe(socket);
    socket.pipe(remote);
  });
  upstream.on("error", () => socket.destroy());
  upstream.end();
});

const marks = new Map<string, string[]>();
const hosted = new ConvexHttpClient(url);
const rtts: number[] = [];
const edit = async (id: string): Promise<void> => {
  const started = Date.now();
  await hosted.mutation(editTitle, { id, title: `remote ${started}` });
  rtts.push(Date.now() - started);
};

const finish = (code: number): never => {
  simctl("terminate", simulator, bundle);
  stream.kill();
  proxy.close();
  for (const socket of held) socket.destroy();
  const summary = Object.fromEntries([...marks].map(([key, values]) => [key, values]));
  console.log(
    JSON.stringify({
      flavor,
      step,
      fresh: flags.includes("--fresh"),
      opened: run.opened,
      online: run.online,
      rtts,
      marks: summary,
    }),
  );
  process.exit(code);
};
const guard = setTimeout(
  () => {
    console.error("the probe stalled past its guard");
    finish(1);
  },
  Number(process.env.PROBE_GUARD_MS ?? 240_000),
);

const stream = spawn("xcrun", [
  "simctl",
  "spawn",
  simulator,
  "log",
  "stream",
  "--style",
  "compact",
  "--level",
  "info",
  "--predicate",
  'subsystem == "dev.convex.embedded.probe"',
]);
stream.stdout.on("data", (chunk: Buffer) => {
  for (const line of run.lines(chunk.toString())) {
    const found = / probe (\S+) (\S+) ?(.*)$/.exec(line);
    if (found === null) continue;
    const [, mark = "", value = "", detail = ""] = found;
    marks.set(mark, [...(marks.get(mark) ?? []), detail === "" ? value : `${value} ${detail}`]);
    if (mark === "failed") console.error(line);
    if (mark === "remote-ready") {
      run.remoteId = detail;
      void edit(detail);
    }
    if (mark === "remote" && rtts.length < 10 && run.remoteId !== undefined)
      void edit(run.remoteId);
    if (mark === "drain-ready") {
      run.drain = { kind: "cut" };
      for (const socket of held) socket.destroy();
    }
    if (mark === "drain-queued") run.drain = { kind: "queued", opened: Date.now() };
    if (mark === "footprint") {
      clearTimeout(guard);
      setTimeout(() => finish(0), 1000);
    }
  }
});

proxy.listen(0, "127.0.0.1", () => {
  const address = proxy.address();
  const port = typeof address === "object" && address !== null ? address.port : 0;
  const deployment = step === "drain" ? `http://127.0.0.1:${port}` : url;
  if (flags.includes("--fresh")) simctl("uninstall", simulator, bundle);
  simctl("install", simulator, app);
  simctl("terminate", simulator, bundle);
  setTimeout(() => {
    spawnSync("xcrun", ["simctl", "launch", simulator, bundle, "-url", deployment, "-step", step], {
      stdio: "ignore",
    });
  }, 1000);
});
