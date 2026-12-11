//! `endpoint`: the vendored endpoint against stock iroh and `iroh-relay` (`stock.rs`, the releases
//! the root `Cargo.toml` pins), and against a relay named by URL (`probe.rs`):
//!
//! - `peer`, `target`, `relay`: the stock processes the `nearby` check spawns;
//! - `gate`: on the stock relays, two endpoints of ours on the native loop's sockets link through
//!   each and echo a frame, and one dials a stock endpoint through it; the token relay admits ours
//!   with its token and refuses it without, and a relay offering no protocol v3 refuses ours for
//!   `version`; a book holding an address nothing answers at beside the relay links, one holding
//!   the peer's own address links and moves to a direct path, and two endpoints with no relay link
//!   at the address alone, each link sending nothing once idle, the unanswering address's path
//!   ended (docs/spec/sync/peers.yaml, Dialed); two endpoints passing datagrams in memory count a
//!   handshake's flights, datagrams and bytes, and those of a dial to another contract, which
//!   ends `contract` on the acceptor's answer with no timer wake (`handshake.rs`); and a stock
//!   endpoint whose TLS offers X25519 alone is refused `contract` (docs/spec/sync/peers.yaml,
//!   Gated). One row each, `pass` or `FAIL`;
//! - `probe <url>`: two endpoints of ours link through the relay at `url` and echo a frame, the
//!   one run that reaches past this machine (n0's public relays: `https://euc1-1.relay.n0.iroh.link`).

mod handshake;
mod probe;
mod stock;

use std::process::ExitCode;

use probe::Relay;

pub(crate) fn run(args: &[String]) -> ExitCode {
    match args.split_first() {
        Some((what, rest)) if what == "peer" => {
            stock::peers(rest);
            ExitCode::SUCCESS
        }
        Some((what, rest)) if what == "target" => {
            stock::target(rest);
            ExitCode::SUCCESS
        }
        Some((what, rest)) if what == "relay" => {
            stock::relays(rest);
            ExitCode::SUCCESS
        }
        Some((what, _)) if what == "gate" => gate(),
        Some((what, [url])) if what == "probe" => {
            let relay = Relay {
                url,
                root: None,
                token: None,
            };
            report(&format!("probe {url}"), probe::linked(&relay, None))
        }
        _ => {
            eprintln!(
                "usage: bench endpoint peer | target | relay [<port> <url>] | gate | probe <url>"
            );
            ExitCode::FAILURE
        }
    }
}

fn report(row: &str, outcome: Result<String, String>) -> ExitCode {
    match outcome {
        Ok(line) => {
            println!("gate endpoint {row}: pass ({line})");
            ExitCode::SUCCESS
        }
        Err(line) => {
            println!("gate endpoint {row}: FAIL ({line})");
            ExitCode::FAILURE
        }
    }
}

fn expect(down: &str, why: &str) -> Result<String, String> {
    if down == why {
        Ok(format!("down: {down}"))
    } else {
        Err(format!("down: {down}, not {why}"))
    }
}

fn gate() -> ExitCode {
    let (ready, stock) = std::sync::mpsc::channel();
    let (end, ended) = tokio::sync::oneshot::channel();
    let served = std::thread::spawn(move || stock::serve(ready, ended));
    let Ok(stock) = stock.recv() else {
        eprintln!("gate endpoint: the stock side ended before it served");
        return ExitCode::FAILURE;
    };
    let rows = [
        report(
            "plain relay",
            probe::linked(
                &Relay {
                    url: &stock.http,
                    root: None,
                    token: None,
                },
                Some(stock.plain),
            ),
        ),
        report(
            "tls relay",
            probe::linked(
                &Relay {
                    url: &stock.https,
                    root: Some(&stock.certificate),
                    token: None,
                },
                Some(stock.secure),
            ),
        ),
        report(
            "token relay",
            probe::linked(
                &Relay {
                    url: &stock.admits,
                    root: None,
                    token: Some(stock::TOKEN),
                },
                None,
            ),
        ),
        report(
            "token relay without it",
            probe::refused(&Relay {
                url: &stock.admits,
                root: None,
                token: None,
            })
            .and_then(|down| expect(&down, "denied")),
        ),
        report(
            "black-holed address beside the relay",
            probe::blackholed(&Relay {
                url: &stock.http,
                root: None,
                token: None,
            }),
        ),
        report(
            "direct address beside the relay",
            probe::direct(&Relay {
                url: &stock.http,
                root: None,
                token: None,
            }),
        ),
        report("nearby with no relay", probe::nearby()),
        report("handshake counted", handshake::linked()),
        report("another contract counted", handshake::refused()),
        report(
            "stock endpoint offering X25519 alone",
            probe::unshared(stock.classical.0, stock.classical.1),
        ),
        report(
            "relay offering no v3",
            probe::refused(&Relay {
                url: &stock.older,
                root: None,
                token: None,
            })
            .and_then(|down| expect(&down, "version")),
        ),
    ];
    end.send(()).ok();
    served.join().ok();
    if rows.iter().all(|row| *row == ExitCode::SUCCESS) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
