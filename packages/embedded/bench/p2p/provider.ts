// The bench's passkey provider on iOS simulators (`bench/passkeys/ios`), as the pair harness
// (`bench/p2p.ts`) needs it before a simulator can sign up: the provider app built once, the
// relying party's well-known files served over HTTPS as the deployed domain serves them, and on
// each simulator the run's certificate authority trusted, the provider turned on, and the passkey
// sheet answered by the bench's UI test. A simulator reads a `?mode=developer` associated domain
// from the domain itself, with no switch: its `swcutil` has no `developer-mode` command. Never shipped: `bench/` alone imports it.
import { type ChildProcess, spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { lookup } from "node:dns/promises";
import { createServer, type Server } from "node:https";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

import { exec, ROOT } from "./host.ts";

const PROJECT = join(ROOT, "packages/embedded/bench/passkeys/ios");
/** The provider's container app, which also names the subsystem the provider logs under. */
const CONTAINER = "dev.convex.embedded.passkeys";
const PROVIDER = `${CONTAINER}.provider`;
/** The hang guard of the provider's election. */
const ENABLE_MS = 600_000;
/** The hang guard of swcd's association and of one sign-up sheet's answer. */
const STEP_MS = 300_000;

export class Provider {
  private readonly server: Server;
  private readonly derived: string;
  private readonly authority: string;
  /** The UI test or install last asked for, which the next one runs after. */
  private queue: Promise<unknown> = Promise.resolve();

  private constructor(server: Server, derived: string, authority: string) {
    this.server = server;
    this.derived = derived;
    this.authority = authority;
  }

  /**
   * Builds the provider under `target`, and serves `rpId`'s `/.well-known` files on port 443 from
   * the deployment's HTTP actions at `site`. The hosts file must send `rpId` here: only an
   * administrator writes it.
   */
  static async open(target: string, rpId: string, site: string): Promise<Provider> {
    const { address } = await lookup(rpId);
    if (address !== "127.0.0.1")
      throw new Error(`${rpId} resolves to ${address}: add "127.0.0.1 ${rpId}" to /etc/hosts`);
    const derived = join(target, "passkeys");
    await exec("xcodegen", ["generate", "--quiet"], { cwd: PROJECT });
    await exec("xcodebuild", [
      "-project",
      join(PROJECT, "Passkeys.xcodeproj"),
      "-scheme",
      "Passkeys",
      "-sdk",
      "iphonesimulator",
      "-arch",
      "arm64",
      "-derivedDataPath",
      derived,
      "-quiet",
      "build-for-testing",
    ]);
    const tls = join(derived, "tls", rpId);
    mkdirSync(tls, { recursive: true });
    const file = (name: string) => join(tls, name);
    if (!existsSync(file("leaf.pem"))) {
      writeFileSync(
        file("ext"),
        `subjectAltName=DNS:${rpId}\nextendedKeyUsage=serverAuth\nbasicConstraints=CA:FALSE\n`,
      );
      const openssl = (...args: string[]) => exec("openssl", args, { cwd: tls });
      await openssl(
        "req",
        "-x509",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-days",
        "300",
        "-keyout",
        "ca.key",
        "-out",
        "ca.pem",
        "-subj",
        "/CN=Convex Embedded bench",
      );
      await openssl(
        "req",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-keyout",
        "leaf.key",
        "-out",
        "leaf.csr",
        "-subj",
        `/CN=${rpId}`,
      );
      await openssl(
        "x509",
        "-req",
        "-in",
        "leaf.csr",
        "-CA",
        "ca.pem",
        "-CAkey",
        "ca.key",
        "-CAcreateserial",
        "-days",
        "300",
        "-extfile",
        "ext",
        "-out",
        "leaf.pem",
      );
    }
    const server = createServer(
      { key: readFileSync(file("leaf.key")), cert: readFileSync(file("leaf.pem")) },
      (request, response) => {
        fetch(`${site}${request.url ?? "/"}`).then(
          async (answer) => {
            response.writeHead(answer.status, { "content-type": "application/json" });
            response.end(Buffer.from(await answer.arrayBuffer()));
          },
          () => response.writeHead(502).end(),
        );
      },
    );
    await new Promise<void>((resolve, reject) => {
      server.once("error", reject);
      server.listen(443, resolve);
    });
    return new Provider(server, derived, file("ca.pem"));
  }

  /**
   * Runs `setup`, a simulator's whole setup or teardown, after every one and UI test queued before
   * it, none beside it: two simulators readied at once (iOS 27.3) left CoreSimulator answering
   * neither, nor any later `simctl` call. {@link prepare} and {@link install} run inside it.
   */
  alone<T>(setup: () => Promise<T>): Promise<T> {
    return this.queued(setup);
  }

  /**
   * Readies a fresh simulator: the authority trusted, the provider installed and elected, each call
   * named to `stage` as it starts. Run inside {@link alone}.
   */
  async prepare(udid: string, stage: (what: string) => void): Promise<void> {
    stage("add-root-cert");
    await exec("xcrun", ["simctl", "keychain", udid, "add-root-cert", this.authority]);
    stage("install provider");
    await exec("xcrun", [
      "simctl",
      "install",
      udid,
      join(this.derived, "Build/Products/Debug-iphonesimulator/Passkeys.app"),
    ]);
    // Elects the credential provider extension directly through PlugInKit: iOS 27.0/27.1
    // simulators return false from `requestToTurnOnCredentialProviderExtension()` without raising
    // a prompt, whereas `pluginkit -e use` turns the extension on headlessly. The election is the
    // setting: the passkey sheet offers an elected provider with no launch of its container app.
    stage("pluginkit -e use");
    await this.follow(udid, 'process == "pkd"', "PlugInKit never held the provider elected", {
      ms: ENABLE_MS,
      start: (signal) =>
        exec("xcrun", ["simctl", "spawn", udid, "pluginkit", "-e", "use", "-i", PROVIDER], {
          signal,
        }),
      held: (signal) => this.elected(udid, signal),
    });
    stage("elected");
  }

  /**
   * Follows the lines `predicate` picks on `udid` until `held` answers true, as the event of the
   * work those lines log. Once `log stream` names its filter `start` runs, so no line of its work
   * is missed; then `held` is read, and read again after any line that came while a read ran or
   * once it ended. Fails, naming `failure` and its last lines, past `ms` or as the stream ends;
   * once settled, every call still running is killed and a read that answers starts nothing.
   */
  private async follow(
    udid: string,
    predicate: string,
    failure: string,
    step: {
      ms: number;
      start: (signal: AbortSignal) => Promise<unknown>;
      held: (signal: AbortSignal) => Promise<boolean>;
    },
  ): Promise<void> {
    const stream = spawn(
      "xcrun",
      ["simctl", "spawn", udid, "log", "stream", "--style", "compact", "--predicate", predicate],
      { stdio: ["ignore", "pipe", "pipe"] },
    );
    const out = createInterface({ input: stream.stdout ?? process.stdin });
    const err = createInterface({ input: stream.stderr ?? process.stdin });
    // `unattached` until the stream names its filter, `started` while `start` runs, `read` while
    // `held` runs, `stale` when a line came during that read, `quiet` between lines.
    type State = "unattached" | "started" | "read" | "stale" | "quiet" | "settled";
    let state: State = "unattached";
    const calls = new AbortController();
    let guard: ReturnType<typeof setTimeout> | undefined;
    try {
      await new Promise<void>((resolve, reject) => {
        const seen: string[] = [];
        const settle = (error?: Error): void => {
          if (state === "settled") return;
          state = "settled";
          calls.abort();
          if (error === undefined) resolve();
          else reject(error);
        };
        const fail = (why: unknown): void => {
          if (state === "settled") return;
          settle(
            new Error(
              `${failure} on ${udid}: ${why instanceof Error ? why.message : String(why)} (${state}; last lines: ${seen.join(" / ")})`,
            ),
          );
        };
        const read = (): void => {
          state = "read";
          step.held(calls.signal).then((held) => {
            if (state === "settled") return;
            if (held) settle();
            else if (state === "stale") read();
            else state = "quiet";
          }, fail);
        };
        const heard = (line: string): void => {
          if (state === "settled") return;
          seen.push(line.slice(-160));
          if (seen.length > 8) seen.shift();
          if (state === "unattached" && line.includes("Filtering the log data")) {
            state = "started";
            step.start(calls.signal).then(() => {
              if (state === "started") read();
            }, fail);
          } else if (state === "read") state = "stale";
          else if (state === "quiet") read();
        };
        out.on("line", heard);
        err.on("line", heard);
        stream.once("error", fail);
        stream.once("close", () => fail("the log stream ended"));
        guard = setTimeout(() => fail(`not within ${step.ms} ms`), step.ms);
      });
    } finally {
      clearTimeout(guard);
      calls.abort();
      out.close();
      err.close();
      stream.kill();
    }
  }

  /** Whether PlugInKit on `udid` holds the provider extension elected for use (`+`). */
  private async elected(udid: string, signal: AbortSignal): Promise<boolean> {
    const shown = await exec(
      "xcrun",
      ["simctl", "spawn", udid, "pluginkit", "-m", "-i", PROVIDER],
      { signal },
    );
    return /^\s*\+/m.test(shown);
  }

  /**
   * Installs `app` on `udid` and returns once the simulator's swcd holds the app's webcredentials
   * association with the relying party checked, which it makes only after the install; a passkey
   * request before that fails (`ASAuthorizationError` 1004). swcd's lines are the event of its work.
   */
  async install(udid: string, app: string): Promise<void> {
    const bundle = (
      await exec("plutil", ["-extract", "CFBundleIdentifier", "raw", join(app, "Info.plist")])
    ).trim();
    await this.follow(udid, 'process == "swcd"', `swcd never held ${bundle}'s association`, {
      ms: STEP_MS,
      start: (signal) => exec("xcrun", ["simctl", "install", udid, app], { signal }),
      held: (signal) => this.associated(udid, bundle, signal),
    });
  }

  /** Whether swcd's table on `udid` holds `bundle`'s webcredentials association, checked. */
  private async associated(udid: string, bundle: string, signal: AbortSignal): Promise<boolean> {
    // A path with no leading `/` resolves inside the simulator; the host's own swcutil does not run there.
    const shown = await exec(
      "xcrun",
      [
        "simctl",
        "spawn",
        udid,
        `System/Library/PrivateFrameworks/SharedWebCredentials.framework/Support/swcutil`,
        "show",
      ],
      { cwd: tmpdir(), signal },
    );
    return shown
      .split(/^-+$/m)
      .some(
        (entry) =>
          /Service:\s+webcredentials/.test(entry) &&
          new RegExp(`App ID:\\s+\\S+\\.${bundle.replaceAll(".", "\\.")}\\s`).test(entry) &&
          /Last Checked:/.test(entry),
      );
  }

  /**
   * Answers the passkey sheet `bundle` raises on `udid` until the provider has completed the
   * sign-up (`passkeys registered`), and answers when the provider logged it, on this machine's
   * clock, after every UI test queued before it; started before the app
   * is launched, so no sheet comes before the test is looking. The provider's `passkeys refused`,
   * the test ending by itself, the stream ending, `cancel` or the guard fails it. The queue goes
   * on only once the test's process group has closed: two test sessions over one derived data
   * directory block each other.
   */
  answer(udid: string, bundle: string, cancel: AbortSignal): Promise<number> {
    return this.queued(
      () =>
        new Promise<number>((resolve, reject) => {
          const failed = (why: string) => new Error(`Sheets/testAnswer on ${udid}: ${why}`);
          if (cancel.aborted) return reject(failed("cancelled"));
          const stream = spawn(
            "xcrun",
            [
              "simctl",
              "spawn",
              udid,
              "log",
              "stream",
              "--style",
              "compact",
              "--predicate",
              `subsystem == "${CONTAINER}"`,
            ],
            { stdio: ["ignore", "pipe", "pipe"] },
          );
          const out = createInterface({ input: stream.stdout ?? process.stdin });
          const err = createInterface({ input: stream.stderr ?? process.stdin });
          const output: Buffer[] = [];
          const told = () => Buffer.concat(output).toString().slice(-2000);
          // Once `answered` or `failed`, the test is ending and only its close settles; the guard
          // alone escalates.
          type State =
            | { kind: "unattached" }
            | { kind: "asked"; run: ChildProcess }
            | { kind: "answered"; run: ChildProcess; at: number }
            | { kind: "failed"; run: ChildProcess; error: Error }
            | { kind: "settled" };
          let state: State = { kind: "unattached" };
          const settle = (error: Error | undefined): void => {
            if (state.kind === "settled") return;
            const at = state.kind === "answered" ? state.at : 0;
            state = { kind: "settled" };
            clearTimeout(guard);
            cancel.removeEventListener("abort", cancelled);
            out.close();
            err.close();
            stream.kill();
            if (error === undefined) resolve(at);
            else reject(error);
          };
          // The test runs as a process group of its own: xcodebuild cancels a run on SIGINT, as a
          // terminal's Ctrl-C sends it to the whole group, and SIGKILL leaves no child holding the
          // pipes its close waits on.
          const signal = (run: ChildProcess, sent: NodeJS.Signals): void => {
            if (run.pid === undefined) return;
            try {
              process.kill(-run.pid, sent);
            } catch {
              // The group has already exited; its close settles.
            }
          };
          const fail = (error: Error): void => {
            if (state.kind === "asked") {
              state = { kind: "failed", run: state.run, error };
              signal(state.run, "SIGINT");
            } else if (state.kind === "unattached") settle(error);
          };
          const cancelled = (): void => fail(failed("cancelled"));
          const begin = (): void => {
            const run = spawn(
              "xcodebuild",
              [
                "test-without-building",
                "-project",
                join(PROJECT, "Passkeys.xcodeproj"),
                "-scheme",
                "Passkeys",
                "-destination",
                `id=${udid}`,
                "-derivedDataPath",
                this.derived,
                "-only-testing:PasskeysUITests/Sheets/testAnswer",
              ],
              {
                env: { ...process.env, TEST_RUNNER_NOTES_BUNDLE: bundle },
                stdio: ["ignore", "pipe", "pipe"],
                detached: true,
              },
            );
            run.stdout?.on("data", (chunk: Buffer) => output.push(chunk));
            run.stderr?.on("data", (chunk: Buffer) => output.push(chunk));
            run.once("error", (error) => settle(failed(`did not start: ${error.message}`)));
            run.once("close", () => {
              if (state.kind === "answered") settle(undefined);
              else if (state.kind === "failed") settle(state.error);
              else settle(failed(`ended unanswered: ${told()}`));
            });
            state = { kind: "asked", run };
          };
          const heard = (line: string): void => {
            if (state.kind === "unattached" && line.includes("Filtering the log data")) begin();
            else if (state.kind !== "asked") return;
            else if (line.includes("passkeys registered")) {
              const at = logged(line);
              if (at === undefined)
                return fail(failed(`no time in the line ${line.slice(0, 120)}`));
              state = { kind: "answered", run: state.run, at };
              signal(state.run, "SIGINT");
            } else if (line.includes("passkeys refused"))
              fail(failed(`the provider refused the sign-up: ${line.slice(-200)}`));
          };
          out.on("line", heard);
          err.on("line", heard);
          stream.once("error", (error) => fail(failed(`its log stream: ${error.message}`)));
          stream.once("close", () => fail(failed("the log stream ended")));
          cancel.addEventListener("abort", cancelled, { once: true });
          const guard = setTimeout(() => {
            const timedOut = failed(`not within ${STEP_MS} ms: ${told()}`);
            if (state.kind === "unattached") return settle(timedOut);
            if (state.kind === "settled") return;
            if (state.kind === "asked") state = { kind: "failed", run: state.run, error: timedOut };
            signal(state.run, "SIGKILL");
          }, STEP_MS);
        }),
    );
  }

  close(): void {
    this.server.close();
  }

  /**
   * Runs `make` after everything queued before it: test sessions over one derived data directory
   * block one another, each waiting for the other to end.
   */
  private queued<T>(make: () => Promise<T>): Promise<T> {
    const next = this.queue.then(make);
    this.queue = next.catch(() => undefined);
    return next;
  }
}

/**
 * When a `log stream --style compact` line was logged, on this machine's clock: a simulator logs
 * in its host's time zone, as `Date.parse` reads a time with none.
 */
const logged = (line: string): number | undefined => {
  const parts = /^(\d{4}-\d\d-\d\d) (\d\d:\d\d:\d\d\.\d+)/.exec(line);
  return parts === null ? undefined : Date.parse(`${parts[1]}T${parts[2]?.slice(0, 12)}`);
};
