//! docs/spec/fields/sealed.yaml, Opened, Image

use value::{Domain, Value};

use super::session::{Document, Fault, Session, fault, page_fault};
use super::state::Buffer;
use crate::sealer::{Inputs, Unsealed, marked};

/// docs/spec/fields/sealed.yaml, Opened
struct Handed {
    read: Inputs,
    sealed: bool,
}

impl Session<'_, '_> {
    /// docs/spec/fields/sealed.yaml, Opened
    pub(super) fn place(&mut self, table: &str, rows: &Buffer) -> Result<(), Fault> {
        if !self.writing() || !self.env.sealer.sealing() {
            return Ok(());
        }
        let mut index = Vec::new();
        for row in rows.rows() {
            let places = self
                .env
                .sealer
                .places(table, row, &mut index)
                .map_err(|refusal| page_fault(&refusal))?;
            for (envelope, place) in places {
                self.state.kept.place(&envelope, place);
            }
        }
        Ok(())
    }

    /// docs/spec/fields/sealed.yaml, Opened
    #[inline(never)]
    pub(super) fn open(&mut self, argument: &Value) -> Result<Value, Fault> {
        if !self.writing() {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "ctx.open computes over sealed values in a mutation alone",
            ));
        }
        let inputs = argument
            .get("inputs")
            .and_then(Value::as_array)
            .ok_or_else(|| fault("EMBEDDED_INVALID_ARGUMENT", &value::Reach::open("")))?;
        let mut handed = Handed {
            read: Inputs {
                reads: Vec::new(),
                argued: Vec::new(),
                enveloped: false,
            },
            sealed: false,
        };
        let opened = inputs
            .iter()
            .map(|input| self.input(input, &mut handed))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|unsealed| {
                if let Some(unready) = unsealed.unready {
                    self.state.waits(unready);
                }
                unsealed.failure
            })?;
        if handed.sealed {
            self.state.kept.read(handed.read);
        } else {
            self.state.kept.bare();
        }
        // docs/spec/fields/sealed.yaml, Opened
        let mut answer = value::Object::new();
        answer.insert("opened", Value::Array(opened));
        answer.insert("sealed", Value::Boolean(handed.sealed));
        Ok(Value::Object(answer))
    }

    /// docs/spec/fields/sealed.yaml, Call, Opened
    fn input(&mut self, input: &Value, handed: &mut Handed) -> Result<Value, Unsealed> {
        let Value::Bytes(envelope) = input else {
            return Ok(input.clone());
        };
        let kept = &self.state.kept;
        if let Some(n) = marked(envelope)
            && let Some((plain, read)) = kept.computed(n)
        {
            handed.read.reads.extend_from_slice(&read.reads);
            handed.read.argued.extend_from_slice(&read.argued);
            handed.read.enveloped |= read.enveloped;
            let keyless = match kept.argument(n) {
                Some(argument) => self.env.sealer.keyless_argument(self.env.store, argument)?,
                None => false,
            };
            handed.sealed |= !keyless;
            return Ok(plain.clone());
        }
        handed.sealed = true;
        handed.read.enveloped = true;
        let digest = Domain::VALUE.hash(envelope);
        if !kept.unread(&digest) {
            handed.read.reads.push(digest);
        }
        let Some(place) = kept.placed(envelope) else {
            return Ok(input.clone());
        };
        self.env.sealer.open_placed(self.env.store, place, envelope)
    }

    /// docs/spec/fields/sealed.yaml, Opened
    #[inline(never)]
    pub(super) fn opened(&mut self, argument: &Value) -> Result<Value, Fault> {
        let value = argument.get("value").cloned().unwrap_or(Value::Null);
        self.state.kept.opened(value).ok_or_else(|| {
            fault(
                "EMBEDDED_INVARIANT",
                "ctx.open's result arrived with no read before it",
            )
        })
    }

    /// docs/spec/fields/sealed.yaml, Image
    pub(super) fn sealed_writes(
        &mut self,
        table: &str,
        id: &str,
        fields: &Document<'_>,
    ) -> Result<(), Fault> {
        for (name, bytes) in &fields.fields {
            if !self.env.sealer.sealed_field(table, name) {
                continue;
            }
            match Value::decode(bytes).map_err(|refusal| page_fault(&refusal))? {
                Value::Bytes(held) if marked(&held).is_none() => {}
                _ => self.state.kept.wrote(table, id, name),
            }
        }
        Ok(())
    }
}
