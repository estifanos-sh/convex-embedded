//! docs/spec/fields/sealed.yaml, Quoted

use binding::{CallRequest, CoreAnswer, Failure};
use value::{Object, Value};

/// docs/spec/errors/codes.yaml, Rejected
const REJECTED: &str = "EMBEDDED_REJECTED";

/// docs/spec/fields/sealed.yaml, Quoted
#[derive(Clone)]
pub(crate) enum Recorded {
    Whole(Failure),
    Coded {
        code: String,
        refusal: Option<String>,
    },
}

impl Recorded {
    /// docs/spec/fields/sealed.yaml, Quoted; docs/spec/errors/codes.yaml, Forged
    pub(crate) fn of(answer: &CoreAnswer, sealed: bool) -> Option<Self> {
        let (CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) = answer else {
            return None;
        };
        if !sealed {
            return Some(Self::Whole(failure.clone()));
        }
        let code = failure
            .code
            .as_deref()
            .filter(|code| code.starts_with("EMBEDDED_"));
        Some(Self::Coded {
            code: code.unwrap_or(REJECTED).to_owned(),
            refusal: code.and_then(|_| failure.refusal.clone()),
        })
    }

    /// docs/spec/runtime/kernel.yaml, Traced
    pub(crate) fn failure(self) -> Failure {
        match self {
            Self::Whole(failure) => failure,
            Self::Coded { code, refusal } => Failure {
                refusal,
                ..Failure::coded(&code, code.as_str())
            },
        }
    }

    /// docs/spec/runtime/kernel.yaml, Dispatched
    pub(crate) fn uncaught(&self) -> String {
        match self {
            Self::Whole(failure) => format!(
                "Uncaught {}: {}",
                failure.name.as_deref().unwrap_or("Error"),
                failure.message
            ),
            Self::Coded {
                code,
                refusal: Some(reason),
            } => format!("Uncaught Error: {code} {reason}"),
            Self::Coded {
                code,
                refusal: None,
            } => format!("Uncaught Error: {code}"),
        }
    }

    /// docs/spec/mutations/revisions.yaml, Called
    pub(crate) fn kept(&self) -> (&str, Value) {
        let (code, message, data) = match self {
            Self::Whole(failure) => (
                failure.code.as_deref().unwrap_or(REJECTED),
                &failure.message,
                failure.data.as_ref(),
            ),
            Self::Coded { code, .. } => (code.as_str(), code, None),
        };
        let mut kept = Object::from([("message", Value::String(message.clone()))]);
        if let Some(data) = data {
            kept.insert("data", data.clone());
        }
        (code, Value::Object(kept))
    }
}

impl crate::open::Open {
    /// docs/spec/fields/sealed.yaml, Quoted
    pub(crate) fn quotes(&self, request: &CallRequest) -> bool {
        self.handlers
            .as_ref()
            .is_none_or(|handlers| handlers.seals(&request.name, &request.args))
    }
}

/// docs/spec/fields/sealed.yaml, Quoted
pub(crate) struct Told {
    answer: CoreAnswer,
    recorded: Option<Box<Recorded>>,
}

impl Told {
    pub(crate) fn of(answer: CoreAnswer, sealed: bool) -> Self {
        let recorded = Recorded::of(&answer, sealed).map(Box::new);
        Self { answer, recorded }
    }

    /// docs/spec/mutations/online.yaml, Barrier
    pub(crate) fn barred(answer: CoreAnswer, sealed: bool, barred: remote::Refusal) -> Self {
        let mut named = answer.clone();
        if let CoreAnswer::Threw { failure } = &mut named {
            let (code, refusal) = match barred {
                remote::Refusal::Sealed => (None, None),
                remote::Refusal::Unheld => (Some("EMBEDDED_UNHELD"), None),
                remote::Refusal::Limit => (Some("EMBEDDED_INADMISSIBLE"), Some("limitExceeded")),
            };
            failure.code = code.map(str::to_owned);
            failure.refusal = refusal.map(str::to_owned);
        }
        let recorded = Recorded::of(&named, sealed).map(Box::new);
        Self { answer, recorded }
    }

    pub(crate) fn recorded(&self) -> Option<&Recorded> {
        self.recorded.as_deref()
    }

    pub(crate) const fn left(&self) -> bool {
        matches!(self.answer, CoreAnswer::Left)
    }

    /// docs/spec/runtime/tabs.yaml, Receipt
    pub(crate) fn heard(&self) -> CoreAnswer {
        self.answer.clone()
    }

    pub(crate) fn caller(self) -> CoreAnswer {
        self.answer
    }
}
