//! What the folds after a kept one took away, as `component/chunked/later.ts` reads it, by single
//! characters: walked from the newest record back (docs/spec/fields/log.yaml, Follow).

use std::collections::HashSet;

use sequence::chunk::key::{Run, resolve};
use sequence::chunk::op::{Landed, Op};
use sequence::chunk::text::Span;

type Char = (Vec<String>, Run, i64);

#[derive(Default)]
pub(super) struct Later {
    gone: HashSet<Char>,
    painted: HashSet<(String, Char)>,
}

impl Later {
    /// Whether `landed` put nothing a later record took away, and is of a text whole.
    pub(super) fn leaves(&mut self, landed: &Landed) -> Result<bool, sequence::Error> {
        for edited in landed.edits.iter().rev() {
            for op in edited.ops.iter().rev() {
                let chars = |spans: &[Span]| -> Result<Vec<Char>, sequence::Error> {
                    let mut out = Vec::new();
                    for span in spans {
                        let run = resolve(&span.run, &[landed.index])?;
                        for off in (span.off..).take(span.len) {
                            out.push((edited.address.clone(), Run::clone(&run), off));
                        }
                    }
                    Ok(out)
                };
                let left = match op {
                    Op::Insert { spans, .. } => {
                        chars(spans)?.iter().all(|each| !self.gone.contains(each))
                    }
                    Op::Delete { spans } => {
                        self.gone.extend(chars(spans)?);
                        true
                    }
                    Op::Mark { key, spans, .. } => {
                        let mut left = false;
                        for each in chars(spans)? {
                            let gone = self.gone.contains(&each);
                            left |= self.painted.insert((key.clone(), each)) && !gone;
                        }
                        left
                    }
                    _ => false,
                };
                if !left {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}
