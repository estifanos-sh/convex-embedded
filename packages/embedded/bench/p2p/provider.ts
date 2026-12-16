// The bench's passkey provider on iOS simulators (`bench/passkeys/ios`), as the pair harness
// (`bench/p2p.ts`) needs it before a simulator can sign up: the provider app built once, the
// relying party's well-known files served over HTTPS as the deployed domain serves them, and on
// each simulator the run's certificate authority trusted, the provider turned on, and the passkey
// sheet answered by the bench's UI test. A simulator reads a `?mode=developer` associated domain
// from the domain itself, with no switch: its `swcutil` has no `developer-mode` command. Never shipped: `bench/` alone imports it.
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { lookup } from "node:dns/promises";
import { createServer, type Server } from "node:https";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

import { exec, ROOT } from "./host.ts";

const PROJECT = join(ROOT, "packages/embedded/bench/passkeys/ios");
/** The provider's container app, which also names the subsystem it logs under. */
const CONTAINER = "dev.convex.embedded.passkeys";
const ENABLE_MS = 600_000;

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

  /** Readies a fresh simulator: the authority trusted, the provider installed and on. */
  async prepare(udid: string): Promise<void> {
    await exec("xcrun", ["simctl", "keychain", udid, "add-root-cert", this.authority]);
    await exec("xcrun", [
      "simctl",
      "install",
      udid,
      join(this.derived, "Build/Products/Debug-iphonesimulator/Passkeys.app"),
    ]);
    // Elects the credential provider extension directly through PlugInKit: iOS 27.0/27.1
    // simulators return false from `requestToTurnOnCredentialProviderExtension()` without raising
    // a prompt, whereas `pluginkit -e use` turns the extension on headlessly.
    await exec("xcrun", [
      "simctl",
      "spawn",
      udid,
      "pluginkit",
      "-e",
      "use",
      "-i",
      `${CONTAINER}.provider`,
    ]);
    await this.on(udid);
  }

  /**
   * Launches the container app once PlugInKit holds the provider elected, and returns once the app
   * logs that it is on. iOS posts no notification for the setting, and a launch before the election
   * settles can hang without answering, so pkd's lines are the event of its work: at each one the
   * election is read again (`pluginkit -m`), as `install` reads swcd's table, and the app is launched
   * once, never on a timer, so no launch stacks on one that hangs. Bench only.
   */
  private async on(udid: string): Promise<void> {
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
        `process == "pkd" OR subsystem == "${CONTAINER}"`,
      ],
      { stdio: ["ignore", "pipe", "ignore"] },
    );
    const lines = createInterface({ input: stream.stdout ?? process.stdin });
    let guard: ReturnType<typeof setTimeout> | undefined;
    try {
      await new Promise<void>((resolve, reject) => {
        let state: "electing" | "reading" | "again" | "launched" = "electing";
        const read = (): void => {
          state = "reading";
          this.elected(udid).then((elected) => {
            if (elected) {
              state = "launched";
              exec("xcrun", ["simctl", "launch", udid, CONTAINER]).catch(reject);
            } else if (state === "again") read();
            else state = "electing";
          }, reject);
        };
        guard = setTimeout(
          () => reject(new Error(`the provider never turned on on ${udid} (${state})`)),
          ENABLE_MS,
        );
        lines.on("line", (line) => {
          if (line.includes("passkeys on")) return resolve();
          if (line.includes("passkeys provider off"))
            return reject(new Error(`the provider is off on ${udid}`));
          // `log stream` names its filter first, once it reads the log; every later pkd line is
          // pkd's work, which may have settled the election.
          if (state === "electing") read();
          else if (state === "reading") state = "again";
        });
        stream.once("exit", () => reject(new Error(`the log stream of ${udid} ended`)));
      });
    } finally {
      clearTimeout(guard);
      lines.close();
      stream.kill();
    }
  }

  /** Whether PlugInKit on `udid` holds the provider extension elected for use (`+`). */
  private async elected(udid: string): Promise<boolean> {
    const shown = await exec("xcrun", [
      "simctl",
      "spawn",
      udid,
      "pluginkit",
      "-m",
      "-i",
      `${CONTAINER}.provider`,
    ]);
    return /^\s*\+/m.test(shown);
  }

  /**
   * Installs `app` on `udid` and returns once the simulator's swcd holds the app's webcredentials
   * association with the relying party checked, which it makes only after the install; a passkey
   * request before that fails (`ASAuthorizationError` 1004). swcd's table is read again at each
   * line swcd logs, the event of its work.
   */
  async install(udid: string, app: string): Promise<void> {
    const bundle = (
      await exec("plutil", ["-extract", "CFBundleIdentifier", "raw", join(app, "Info.plist")])
    ).trim();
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
        'process == "swcd"',
      ],
      { stdio: ["ignore", "pipe", "ignore"] },
    );
    const lines = createInterface({ input: stream.stdout ?? process.stdin });
    try {
      await new Promise<void>((resolve, reject) => {
        let state: "installing" | "reading" | "again" | "idle" = "installing";
        const read = (): void => {
          state = "reading";
          this.associated(udid, bundle).then((held) => {
            if (held) return resolve();
            if (state === "again") return read();
            state = "idle";
          }, reject);
        };
        lines.on("line", () => {
          if (state === "idle") read();
          else if (state === "reading") state = "again";
        });
        stream.once("exit", () => reject(new Error(`the log stream of ${udid} ended`)));
        exec("xcrun", ["simctl", "install", udid, app]).then(read, reject);
      });
    } finally {
      lines.close();
      stream.kill();
    }
  }

  /** Whether swcd's table on `udid` holds `bundle`'s webcredentials association, checked. */
  private async associated(udid: string, bundle: string): Promise<boolean> {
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
      { cwd: tmpdir() },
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
   * Answers the passkey sheet `bundle` raises on `udid` until its sign-in screen leaves; started
   * before the app is launched, so no sheet comes before the test is looking.
   */
  answer(udid: string, bundle: string): Promise<void> {
    return this.sheet(udid, "testAnswer", { TEST_RUNNER_NOTES_BUNDLE: bundle });
  }

  close(): void {
    this.server.close();
  }

  /**
   * Runs one UI test on `udid` after everything queued before it: test sessions over one derived
   * data directory block one another, each waiting for the other to end.
   */
  private sheet(udid: string, test: string, env: Record<string, string>): Promise<void> {
    return this.queued(() => this.test(udid, test, env));
  }

  private queued(make: () => Promise<void>): Promise<void> {
    const next = this.queue.then(make);
    this.queue = next.catch(() => undefined);
    return next;
  }

  private test(udid: string, test: string, env: Record<string, string>): Promise<void> {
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
        `-only-testing:PasskeysUITests/Sheets/${test}`,
      ],
      { env: { ...process.env, ...env }, stdio: ["ignore", "pipe", "pipe"] },
    );
    const output: Buffer[] = [];
    run.stdout?.on("data", (chunk: Buffer) => output.push(chunk));
    run.stderr?.on("data", (chunk: Buffer) => output.push(chunk));
    return new Promise((resolve, reject) =>
      run.once("exit", (code) =>
        code === 0
          ? resolve()
          : reject(
              new Error(
                `Sheets/${test} on ${udid}: ${Buffer.concat(output).toString().slice(-2000)}`,
              ),
            ),
      ),
    );
  }
}
