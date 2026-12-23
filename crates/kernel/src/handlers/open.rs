//! docs/spec/fields/sealed.yaml, Opened, Image

use value::{Domain, Value};

use super::session::{Document, Fault, Session, fault, page_fault};
use super::state::Buffer;
use crate::sealer::{Inputs, marked};

impl Session<'_, '_> {
    /// docs/spec/fields/sealed.yaml, Opened
    pub(super) fn place(&mut self, table: &str, rows: &Buffer) -> Result<(), Fault> {
        if !self.state.mutation || !self.env.sealer.sealing() {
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
        if !self.state.mutation {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "ctx.open computes over sealed values in a mutation alone",
            ));
        }
        let inputs = argument
            .get("inputs")
            .and_then(Value::as_array)
            .ok_or_else(|| fault("EMBEDDED_INVALID_ARGUMENT", &value::Reach::open("")))?;
        let mut reads = Vec::new();
        let (mut argued, mut enveloped) = (Vec::new(), false);
        let mut opened = Vec::with_capacity(inputs.len());
        let mut sealed = false;
        for input in inputs {
            let Value::Bytes(envelope) = input else {
                opened.push(input.clone());
                continue;
            };
            // docs/spec/fields/sealed.yaml, Call, Opened
            if let Some(n) = marked(envelope)
                && let Some((plain, read)) = self.state.kept.computed(n)
            {
                let plain = plain.clone();
                reads.extend_from_slice(&read.reads);
                argued.extend_from_slice(&read.argued);
                enveloped |= read.enveloped;
                let keyless = match self.state.kept.argument(n) {
                    Some(argument) => self.env.sealer.keyless_argument(self.env.store, argument),
                    None => Ok(false),
                };
                match keyless {
                    Ok(keyless) => sealed |= !keyless,
                    Err(unsealed) => {
                        if let Some(unready) = unsealed.unready {
                            self.state.waits(unready);
                        }
                        return Err(unsealed.failure);
                    }
                }
                opened.push(plain);
                continue;
            }
            sealed = true;
            enveloped = true;
            let digest = Domain::VALUE.hash(envelope);
            if !self.state.kept.unread(&digest) {
                reads.push(digest);
            }
            let Some(place) = self.state.kept.placed(envelope).cloned() else {
                opened.push(input.clone());
                continue;
            };
            match self
                .env
                .sealer
                .open_placed(self.env.store, &place, envelope)
            {
                Ok(plain) => opened.push(plain),
                Err(unsealed) => {
                    if let Some(unready) = unsealed.unready {
                        self.state.waits(unready);
                    }
                    return Err(unsealed.failure);
                }
            }
        }
        if sealed {
            self.state.kept.read(Inputs {
                reads,
                argued,
                enveloped,
            });
        } else {
            self.state.kept.bare();
        }
        // docs/spec/fields/sealed.yaml, Opened
        let mut answer = value::Object::new();
        answer.insert("opened", Value::Array(opened));
        answer.insert("sealed", Value::Boolean(sealed));
        Ok(Value::Object(answer))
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
