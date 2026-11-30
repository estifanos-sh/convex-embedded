//! The token model the twin holds every read to: the Lean model (`lean/Embedded/Tokens.lean`),
//! one `oracle tokens serve` process for the whole run, each history's changes streamed to it one
//! line each and only its checks waited on.

use std::io::{BufRead, BufReader, BufWriter, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use super::Out;

pub(super) struct Model {
    child: Child,
    input: BufWriter<ChildStdin>,
    output: BufReader<ChildStdout>,
    /// `TWIN_TRACE`: every line sent, copied to a file, so the model's own cost is timed apart.
    trace: Option<BufWriter<std::fs::File>>,
    /// Lines sent and checks answered.
    pub lines: u64,
    pub checks: u64,
}

impl Model {
    /// The oracle `TWIN_ORACLE` names, else the workspace's built one.
    pub(super) fn open() -> Out<Self> {
        let oracle = std::env::var("TWIN_ORACLE").unwrap_or_else(|_| {
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../lean/.lake/build/bin/oracle"
            )
            .to_owned()
        });
        let mut child = Command::new(&oracle)
            .args(["tokens", "serve"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| format!("{oracle}: {error} (lake build in lean/)"))?;
        let input = child.stdin.take().ok_or("the oracle's stdin")?;
        let trace = match std::env::var("TWIN_TRACE") {
            Ok(path) => Some(BufWriter::new(
                std::fs::File::create(&path).map_err(|error| format!("{path}: {error}"))?,
            )),
            Err(_) => None,
        };
        let output = child.stdout.take().ok_or("the oracle's stdout")?;
        Ok(Self {
            child,
            input: BufWriter::new(input),
            output: BufReader::new(output),
            trace,
            lines: 0,
            checks: 0,
        })
    }

    pub(super) fn send(&mut self, line: &str) -> Out<()> {
        self.lines += 1;
        if let Some(trace) = &mut self.trace {
            trace
                .write_all(line.as_bytes())
                .and_then(|()| trace.write_all(b"\n"))
                .map_err(|error| format!("the trace: {error}"))?;
        }
        self.input
            .write_all(line.as_bytes())
            .and_then(|()| self.input.write_all(b"\n"))
            .map_err(|error| format!("the oracle: {error}"))
    }

    /// `words`, one intent or several joined by ` | ` (a paper's block insert and the `ref` it
    /// writes), applied to `slot` in order under `owner`.
    pub(super) fn apply(&mut self, slot: &str, owner: &str, words: &str) -> Out<()> {
        for intent in words.split(" | ") {
            self.send(&format!("apply {slot} {owner} {intent}"))?;
        }
        Ok(())
    }

    /// How `observed` differs from the model in `slot`, or none where it does not.
    pub(super) fn differs(&mut self, slot: &str, observed: &str) -> Out<Option<String>> {
        self.send(&format!("differs {slot} {observed}"))?;
        self.input
            .flush()
            .map_err(|error| format!("the oracle: {error}"))?;
        self.checks += 1;
        let mut line = String::new();
        self.output
            .read_line(&mut line)
            .map_err(|error| format!("the oracle: {error}"))?;
        let line = line.trim_end();
        if line == "ok" {
            return Ok(None);
        }
        match line.strip_prefix("differs ") {
            Some(how) => Ok(Some(how.to_owned())),
            None => Err(format!("the oracle answered {line:?}")),
        }
    }
}

impl Drop for Model {
    fn drop(&mut self) {
        self.input.flush().ok();
        if let Some(trace) = &mut self.trace {
            trace.flush().ok();
        }
        self.child.kill().ok();
        self.child.wait().ok();
    }
}
