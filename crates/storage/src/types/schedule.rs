#[derive(Debug, Clone, PartialEq)]
pub struct ScheduledJob {
    pub job_id: String,
    pub kind: ScheduledFunctionKind,
    pub name: String,
    pub args: value::Value,
    pub due_time: i64,
    pub state: ScheduledState,
    pub created_time: i64,
    pub updated_time: i64,
    pub error: Option<String>,
    /// docs/spec/storage/outbox.md, Kept; docs/spec/storage/layout.md, `ScheduleKeys`
    pub call: Option<String>,
}

pub const SCHEDULED_JOB_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;

const LOCAL_FUNCTION_PREFIX: &str = "local/";

impl ScheduledJob {
    #[must_use]
    pub fn local(&self) -> bool {
        self.name.starts_with(LOCAL_FUNCTION_PREFIX)
    }

    /// docs/spec/mutations/scheduler.yaml, Unleased
    #[must_use]
    pub fn pending(
        job_id: String,
        (kind, name): (ScheduledFunctionKind, &str),
        args: value::Value,
        (due_time, now): (i64, i64),
    ) -> Self {
        Self {
            job_id,
            kind,
            name: name.to_owned(),
            args,
            due_time,
            state: ScheduledState::Pending,
            created_time: now,
            updated_time: now,
            error: None,
            call: None,
        }
    }

    /// docs/spec/storage/outbox.md, Items; docs/spec/mutations/scheduler.yaml, Ended
    pub(crate) fn kept(&self) -> value::Value {
        let text = |text: &str| value::Value::String(text.to_owned());
        let mut fields = value::Object::new();
        fields.insert("kind".to_owned(), text(self.kind.as_str()));
        fields.insert("name".to_owned(), text(&self.name));
        fields.insert("args".to_owned(), self.args.clone());
        fields.insert("due".to_owned(), value::Value::Int64(self.due_time));
        fields.insert("state".to_owned(), text(self.state.as_str()));
        fields.insert("created".to_owned(), value::Value::Int64(self.created_time));
        fields.insert("updated".to_owned(), value::Value::Int64(self.updated_time));
        if let Some(error) = &self.error {
            fields.insert("error".to_owned(), text(error));
        }
        if let Some(call) = &self.call {
            fields.insert("call".to_owned(), text(call));
        }
        value::Value::Object(fields)
    }

    /// docs/spec/storage/outbox.md, Items; docs/spec/mutations/scheduler.yaml, Ended
    pub(crate) fn decode(job_id: String, kept: &value::Value) -> Option<Self> {
        let value::Value::Object(fields) = kept else {
            return None;
        };
        let text = |name: &str| match fields.get(name) {
            Some(value::Value::String(text)) => Some(text.clone()),
            _ => None,
        };
        let int = |name: &str| match fields.get(name) {
            Some(value::Value::Int64(int)) => Some(*int),
            _ => None,
        };
        let state = ScheduledState::decode(&text("state")?).filter(ScheduledState::finished)?;
        Some(Self {
            job_id,
            kind: ScheduledFunctionKind::decode(&text("kind")?)?,
            name: text("name")?,
            args: fields.get("args")?.clone(),
            due_time: int("due")?,
            state,
            created_time: int("created")?,
            updated_time: int("updated")?,
            error: text("error"),
            call: text("call"),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobCompletion {
    pub job_id: String,
    pub now_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduledFunctionKind {
    Mutation,
    Action,
}

impl ScheduledFunctionKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mutation => "mutation",
            Self::Action => "action",
        }
    }

    #[must_use]
    pub fn decode(value: &str) -> Option<Self> {
        match value {
            "mutation" => Some(Self::Mutation),
            "action" => Some(Self::Action),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduledState {
    // ast-grep-ignore: no-ing-name -- docs/spec/mutations/scheduler.yaml, Unleased
    Pending,
    InProgress { lease: super::Lease },
    Complete,
    Canceled,
    Failed,
}

impl ScheduledState {
    pub(crate) const CANCELED: &'static str = "canceled";
    pub(crate) const COMPLETE: &'static str = "complete";
    pub(crate) const FAILED: &'static str = "failed";
    pub(crate) const PENDING: &'static str = "pending";
    pub(crate) const IN_PROGRESS: &'static str = "inProgress";

    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => Self::PENDING,
            Self::InProgress { .. } => Self::IN_PROGRESS,
            Self::Complete => Self::COMPLETE,
            Self::Canceled => Self::CANCELED,
            Self::Failed => Self::FAILED,
        }
    }

    #[must_use]
    pub fn decode(value: &str) -> Option<Self> {
        match value {
            Self::PENDING => Some(Self::Pending),
            Self::IN_PROGRESS => Some(Self::InProgress {
                lease: super::Lease::Free,
            }),
            Self::COMPLETE => Some(Self::Complete),
            Self::CANCELED => Some(Self::Canceled),
            Self::FAILED => Some(Self::Failed),
            _ => None,
        }
    }

    pub(crate) fn decode_stored(value: &str, owner: Option<&[u8]>) -> Option<Self> {
        match (Self::decode(value)?, owner) {
            (Self::InProgress { .. }, owner) => Some(Self::InProgress {
                lease: super::Lease::decode(owner)?,
            }),
            (state, None) => Some(state),
            (_, Some(_)) => None,
        }
    }

    #[must_use]
    pub const fn finished(&self) -> bool {
        matches!(self, Self::Complete | Self::Canceled | Self::Failed)
    }

    #[must_use]
    pub fn lease(&self) -> super::Lease {
        match self {
            Self::InProgress { lease } => *lease,
            _ => super::Lease::Free,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Walk<'a> {
    pub created: bool,
    pub order: super::Order,
    pub time: Option<i64>,
    pub id: Option<&'a str>,
    pub inclusive: bool,
    pub limit: usize,
}
