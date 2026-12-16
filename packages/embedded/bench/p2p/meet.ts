// The cross-machine run's meeting point (`p2p.ts --meet`): the orb that runs the run holds the
// deployment and the relay, and each machine runs one device as an agent (`p2p.ts --agent`) that
// connects out to it, since neither machine can reach the other. The run drives each agent's
// device through `RemoteHost` as it drives a local one: the agent runs the commands it is handed in
// order and acknowledges each, and posts its device's lines on the orb's clock, so the approval
// code, the cut and both devices' times are read in one place. Every wait ends on a response or an
// acknowledgment (docs/spec/principles.yaml, Events).
import type { IncomingMessage, ServerResponse } from "node:http";

import { Lines, type Host, type Line, type SignedUp } from "./host.ts";

/** What the orb hands an agent: open a device as `user`, launch it, re-read its clock, cut, close. */
export type Command =
  | { open: string }
  | { launch: string[] }
  | { clock: true }
  | { cut: boolean }
  | { close: true }
  | { end: true };

interface Queued {
  id: number;
  command: Command;
}

/** One side's queue: the commands not yet acknowledged, the polls held open, the acknowledgments awaited. */
class Side {
  readonly name: string;
  host: RemoteHost | undefined;
  /** The agent's device's sign-up, on the orb's clock, as its last acknowledgment carried it. */
  signedUp: SignedUp | undefined;
  private readonly queued: Queued[] = [];
  private next = 1;
  private readonly polls = new Set<{ after: number; response: ServerResponse }>();
  private readonly acks = new Map<number, { resolve: () => void; reject: (e: Error) => void }>();
  private readonly hello: Promise<string>;
  private greet: (kind: string) => void = () => undefined;

  constructor(name: string) {
    this.name = name;
    this.hello = new Promise((resolve) => {
      this.greet = resolve;
    });
  }

  /** The kind the agent runs, once it said hello. */
  greeted(): Promise<string> {
    return this.hello;
  }

  /** Hands `command` to the agent; settles on its acknowledgment. */
  send(command: Command): Promise<void> {
    const id = this.next++;
    this.queued.push({ id, command });
    const acked = new Promise<void>((resolve, reject) => this.acks.set(id, { resolve, reject }));
    for (const poll of this.polls) this.answer(poll);
    return acked;
  }

  poll(after: number, response: ServerResponse): void {
    const poll = { after, response };
    if (this.queued.some((one) => one.id > after)) return this.answer(poll);
    this.polls.add(poll);
    response.on("close", () => this.polls.delete(poll));
  }

  ack(id: number, error: string | undefined, signedUp: SignedUp | undefined): void {
    this.signedUp = signedUp ?? this.signedUp;
    const index = this.queued.findIndex((one) => one.id === id);
    if (index >= 0) this.queued.splice(index, 1);
    const ack = this.acks.get(id);
    this.acks.delete(id);
    if (error === undefined) ack?.resolve();
    else ack?.reject(new Error(`${this.name}: ${error}`));
  }

  said(kind: string): void {
    this.greet(kind);
  }

  private answer(poll: { after: number; response: ServerResponse }): void {
    this.polls.delete(poll);
    poll.response.writeHead(200, { "content-type": "application/json" });
    poll.response.end(JSON.stringify(this.queued.filter((one) => one.id > poll.after)));
  }
}

/** A device on another machine, driven through its agent. */
export class RemoteHost implements Host {
  readonly lines = new Lines();
  readonly name: string;
  private readonly side: Side;

  constructor(side: Side) {
    this.name = side.name;
    this.side = side;
  }

  get signedUp(): SignedUp | undefined {
    return this.side.signedUp;
  }

  async launch(steps: string[]): Promise<void> {
    await this.side.send({ launch: steps });
  }

  async clock(): Promise<void> {
    await this.side.send({ clock: true });
  }

  async close(): Promise<void> {
    await this.side.send({ close: true });
  }
}

/** The orb's side of the meeting point: the routes under `/meet/`, beside the deployment's. */
export class Meet {
  private readonly sides = new Map([
    ["a", new Side("a")],
    ["b", new Side("b")],
  ]);

  /** Both agents' kinds, once each said hello. */
  async kinds(): Promise<string[]> {
    return Promise.all([...this.sides.values()].map((side) => side.greeted()));
  }

  /** A device opened as `user` on side `name`'s machine. */
  async open(name: "a" | "b", user: string): Promise<RemoteHost> {
    const side = this.side(name);
    const host = new RemoteHost(side);
    side.host = host;
    side.signedUp = undefined;
    await side.send({ open: user });
    return host;
  }

  /** Cuts or restores the deployment for both devices, each at its own machine's hop. */
  async cut(closed: boolean): Promise<void> {
    await Promise.all([...this.sides.values()].map((side) => side.send({ cut: closed })));
  }

  async end(): Promise<void> {
    await Promise.all([...this.sides.values()].map((side) => side.send({ end: true })));
  }

  /** Answers a request under `/meet/`; false for any other, which goes to the deployment. */
  route(request: IncomingMessage, response: ServerResponse): boolean {
    const url = new URL(request.url ?? "/", "http://meet");
    const [root, name, verb] = url.pathname.split("/").filter((part) => part !== "");
    if (root !== "meet") return false;
    if (name === "clock") {
      response.writeHead(200, { "content-type": "application/json" });
      response.end(JSON.stringify({ now: Date.now() }));
      return true;
    }
    const side = this.sides.get(name ?? "");
    if (side === undefined) {
      response.writeHead(404).end();
      return true;
    }
    if (verb === "next") {
      side.poll(Number(url.searchParams.get("after") ?? 0), response);
      return true;
    }
    const chunks: Buffer[] = [];
    request.on("data", (chunk: Buffer) => chunks.push(chunk));
    request.on("end", () => {
      const body: unknown = JSON.parse(Buffer.concat(chunks).toString() || "null");
      if (verb === "hello" && typeof body === "string") side.said(body);
      if (verb === "ack" && typeof body === "object" && body !== null && "id" in body) {
        const error = "error" in body && typeof body.error === "string" ? body.error : undefined;
        const up = "signedUp" in body ? body.signedUp : undefined;
        const signedUp =
          typeof up === "object" &&
          up !== null &&
          "at" in up &&
          typeof up.at === "number" &&
          "passkeyMs" in up &&
          typeof up.passkeyMs === "number"
            ? { at: up.at, passkeyMs: up.passkeyMs }
            : undefined;
        side.ack(Number(body.id), error, signedUp);
      }
      if (verb === "lines" && Array.isArray(body))
        for (const line of body) side.host?.lines.push(line);
      response.writeHead(204).end();
    });
    return true;
  }

  private side(name: string): Side {
    const side = this.sides.get(name);
    if (side === undefined) throw new Error(`no side ${name}`);
    return side;
  }
}

/** What an agent's machine gives it: its device, and the hop that cuts that device off. */
export interface Local {
  open(user: string): Promise<Host>;
  cut(closed: boolean): void;
}

/** One machine's side: runs the orb's commands on its one device until the orb ends the run. */
export class Agent {
  private readonly meet: string;
  private readonly name: string;
  private readonly local: Local;
  private host: Host | undefined;
  /** How far the orb's clock runs ahead of this machine's, in ms. */
  private ahead = 0;

  constructor(meet: string, name: string, local: Local) {
    this.meet = meet.replace(/\/$/, "");
    this.name = name;
    this.local = local;
  }

  async run(kind: string): Promise<void> {
    await this.skew();
    await this.post("hello", kind);
    let after = 0;
    for (;;) {
      const commands = await this.poll(after);
      for (const { id, command } of commands) {
        if (id <= after) continue;
        let error: string | undefined;
        process.stdout.write(`agent ${String(id)} ${Object.keys(command).join(",")}\n`);
        try {
          await this.execute(command);
        } catch (thrown) {
          error = thrown instanceof Error ? thrown.message : String(thrown);
        }
        // The device's sign-up rides each acknowledgment, its time on the orb's clock as its lines'.
        const up = this.host?.signedUp;
        const signedUp = up === undefined ? undefined : { ...up, at: up.at + this.ahead };
        await this.post("ack", { id, error, signedUp });
        after = id;
        if ("end" in command) return;
      }
    }
  }

  private async execute(command: Command): Promise<void> {
    if ("open" in command) {
      const host = await this.local.open(command.open);
      this.host = host;
      void this.forward(host);
    } else if ("launch" in command) {
      await this.host?.launch(command.launch);
    } else if ("clock" in command) {
      await this.skew();
      await this.host?.clock?.();
    } else if ("cut" in command) {
      this.local.cut(command.cut);
    } else if ("close" in command) {
      const host = this.host;
      this.host = undefined;
      await host?.close();
    }
  }

  /** Posts `host`'s lines on the orb's clock as they are logged, one post in flight at a time. */
  private async forward(host: Host): Promise<void> {
    let sent = 0;
    while (this.host === host) {
      await host.lines.next(() => true, sent);
      const lines: Line[] = host.lines.all
        .slice(sent)
        .map((line) => ({ at: line.at + this.ahead, message: line.message }));
      sent += lines.length;
      await this.post("lines", lines);
      for (const line of lines)
        process.stdout.write(`${this.name}| ${line.message.slice(0, 200)}\n`);
    }
  }

  /** The commands past `after`; a poll the network ended is asked again, which loses none. */
  private async poll(after: number): Promise<Queued[]> {
    for (;;) {
      try {
        const answer = await fetch(`${this.meet}/meet/${this.name}/next?after=${String(after)}`);
        if (answer.ok) return await answer.json();
      } catch {
        // The poll's connection ended: the orb keeps every command until it is acknowledged.
      }
    }
  }

  private async post(verb: string, body: unknown): Promise<void> {
    const answer = await fetch(`${this.meet}/meet/${this.name}/${verb}`, {
      method: "POST",
      body: JSON.stringify(body),
    });
    if (!answer.ok) throw new Error(`the meeting point answered ${verb} ${String(answer.status)}`);
  }

  /** The median over 8 reads of the orb's clock, each against the midpoint of its round trip. */
  private async skew(): Promise<void> {
    const samples: number[] = [];
    for (let i = 0; i < 8; i++) {
      const before = Date.now();
      const { now } = await (await fetch(`${this.meet}/meet/clock`)).json();
      samples.push(Number(now) - (before + Date.now()) / 2);
    }
    this.ahead = samples.sort((x, y) => x - y)[4] ?? 0;
  }
}
