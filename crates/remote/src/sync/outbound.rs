use uuid::Uuid;

use super::wire::{
    AuthenticationToken, IdentityVersion, QueryId, QuerySetVersion, SerializedArgs, SessionId,
    SessionRequestSeqNumber, Timestamp, UdfPath,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub query_id: QueryId,
    pub udf_path: UdfPath,
    pub args: SerializedArgs,
    /// docs/spec/queries/pagination.yaml, Journal
    pub journal: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuerySetModification {
    Add(Query),
    Remove { query_id: QueryId },
}

/// docs/spec/sync/link.yaml, Written
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientMessage {
    Connect {
        session_id: SessionId,
        connection_count: u32,
        last_close_reason: String,
        max_observed_timestamp: Option<Timestamp>,
        client_ts: Option<u64>,
    },
    ModifyQuerySet {
        base_version: QuerySetVersion,
        new_version: QuerySetVersion,
        modifications: Vec<QuerySetModification>,
    },
    Mutation {
        request_id: SessionRequestSeqNumber,
        udf_path: UdfPath,
        args: SerializedArgs,
    },
    Action {
        request_id: SessionRequestSeqNumber,
        udf_path: UdfPath,
        args: SerializedArgs,
    },
    Authenticate {
        base_version: IdentityVersion,
        token: AuthenticationToken,
    },
}

impl ClientMessage {
    /// docs/spec/sync/link.yaml, Written
    #[must_use]
    pub fn encode(&self) -> String {
        let mut out = String::with_capacity(self.reserve());
        match self {
            Self::Connect {
                session_id,
                connection_count,
                last_close_reason,
                max_observed_timestamp,
                client_ts,
            } => {
                out.push_str(r#"{"type":"Connect","sessionId":"#);
                Self::string(
                    &mut out,
                    session_id
                        .get()
                        .hyphenated()
                        .encode_lower(&mut Uuid::encode_buffer()),
                );
                out.push_str(r#","connectionCount":"#);
                Self::number(&mut out, u64::from(*connection_count));
                out.push_str(r#","lastCloseReason":"#);
                Self::string(&mut out, last_close_reason);
                if let Some(ts) = max_observed_timestamp {
                    out.push_str(r#","maxObservedTimestamp":"#);
                    Self::string(&mut out, &ts.encode());
                }
                if let Some(ts) = client_ts {
                    out.push_str(r#","clientTs":"#);
                    Self::number(&mut out, (*ts).min(i64::MAX.unsigned_abs()));
                }
            }
            Self::ModifyQuerySet {
                base_version,
                new_version,
                modifications,
            } => {
                out.push_str(r#"{"type":"ModifyQuerySet","baseVersion":"#);
                Self::number(&mut out, u64::from(*base_version));
                out.push_str(r#","newVersion":"#);
                Self::number(&mut out, u64::from(*new_version));
                out.push_str(r#","modifications":["#);
                for (index, modification) in modifications.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    match modification {
                        QuerySetModification::Add(query) => {
                            out.push_str(r#"{"type":"Add","queryId":"#);
                            Self::number(&mut out, u64::from(query.query_id));
                            out.push_str(r#","udfPath":"#);
                            Self::string(&mut out, query.udf_path.get());
                            out.push_str(r#","args":"#);
                            query.args.write(&mut out);
                            if let Some(journal) = &query.journal {
                                out.push_str(r#","journal":"#);
                                Self::string(&mut out, journal);
                            }
                            out.push('}');
                        }
                        QuerySetModification::Remove { query_id } => {
                            out.push_str(r#"{"type":"Remove","queryId":"#);
                            Self::number(&mut out, u64::from(*query_id));
                            out.push('}');
                        }
                    }
                }
                out.push(']');
            }
            Self::Mutation {
                request_id,
                udf_path,
                args,
            } => Self::request(&mut out, "Mutation", *request_id, udf_path, args),
            Self::Action {
                request_id,
                udf_path,
                args,
            } => Self::request(&mut out, "Action", *request_id, udf_path, args),
            Self::Authenticate {
                base_version,
                token,
            } => {
                out.push_str(r#"{"type":"Authenticate","baseVersion":"#);
                Self::number(&mut out, u64::from(*base_version));
                match token {
                    AuthenticationToken::User(value) => {
                        out.push_str(r#","tokenType":"User","value":"#);
                        Self::string(&mut out, value);
                    }
                    AuthenticationToken::None => out.push_str(r#","tokenType":"None""#),
                }
            }
        }
        out.push('}');
        out
    }

    /// docs/spec/sync/link.yaml, Written
    fn reserve(&self) -> usize {
        const FIXED: usize = 128;
        FIXED
            + match self {
                Self::Connect {
                    last_close_reason, ..
                } => last_close_reason.len(),
                Self::ModifyQuerySet { modifications, .. } => modifications
                    .iter()
                    .map(|modification| match modification {
                        QuerySetModification::Add(query) => {
                            FIXED
                                + query.udf_path.get().len()
                                + query.args.len()
                                + query.journal.as_ref().map_or_default(String::len)
                        }
                        QuerySetModification::Remove { .. } => FIXED,
                    })
                    .sum(),
                Self::Mutation { udf_path, args, .. } | Self::Action { udf_path, args, .. } => {
                    udf_path.get().len() + args.len()
                }
                Self::Authenticate { token, .. } => match token {
                    AuthenticationToken::User(value) => value.len(),
                    AuthenticationToken::None => 0,
                },
            }
    }

    /// docs/spec/sync/link.yaml, Written
    fn request(
        out: &mut String,
        kind: &str,
        request_id: SessionRequestSeqNumber,
        udf_path: &UdfPath,
        args: &SerializedArgs,
    ) {
        out.push_str(r#"{"type":""#);
        out.push_str(kind);
        out.push_str(r#"","requestId":"#);
        Self::number(out, u64::from(request_id));
        out.push_str(r#","udfPath":"#);
        Self::string(out, udf_path.get());
        out.push_str(r#","args":"#);
        args.write(out);
    }

    /// docs/spec/sync/link.yaml, Written
    fn string(out: &mut String, text: &str) {
        out.push('"');
        for c in text.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if u32::from(c) < 0x20 => {
                    out.push_str("\\u00");
                    value::Hex::push(out, c as u8);
                }
                c => out.push(c),
            }
        }
        out.push('"');
    }

    /// docs/spec/sync/link.yaml, Written
    fn number(out: &mut String, mut value: u64) {
        let mut digits = [0_u8; 20];
        let mut start = digits.len();
        loop {
            start -= 1;
            digits[start] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        for digit in &digits[start..] {
            out.push(char::from(*digit));
        }
    }
}
