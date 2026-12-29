//! docs/spec/runtime/kernel.yaml, Gated, Admitted, Loaded

use std::collections::BTreeMap;

use binding::{CoreAnswer, Stand};

use super::call::{Call, Does, Facts, Next, Stage, Until};
use super::waits::Key;
use super::{Account, Gate, Tenure, offline, signed_out};
use crate::identity::Subject;

/// docs/spec/runtime/kernel.yaml, Gated, Admitted
#[derive(Clone, Copy)]
pub(super) enum Door<'a> {
    Gate(u32, Gate),
    Read {
        source: (u32, u32),
        names: Option<&'a Subject>,
    },
    EndUnread {
        provider: u32,
        nobody: bool,
    },
    GivenUp {
        provider: u32,
        who: Option<&'a Subject>,
    },
    Retired(u32),
    Stood {
        moved: bool,
        named: bool,
    },
    Moved,
}

/// docs/spec/runtime/kernel.yaml, Gated, Admitted
pub(super) enum Verdict {
    Serve,
    Wait,
    Left,
    Offline,
}

/// docs/spec/runtime/kernel.yaml, Gated, Admitted
pub(super) fn verdict(gates: &BTreeMap<u32, Gate>, tenure: &Tenure, stand: &Stand) -> Verdict {
    match stand {
        Stand::Any => Verdict::Serve,
        Stand::Provider { provider } => match gates.get(provider) {
            Some(Gate::Admitted) => Verdict::Serve,
            Some(Gate::Awaited) => Verdict::Wait,
            Some(Gate::Offline) => Verdict::Offline,
            None => Verdict::Left,
        },
        Stand::Partition { key } => {
            if tenure.key == *key {
                Verdict::Serve
            } else {
                Verdict::Left
            }
        }
    }
}

impl Door<'_> {
    /// docs/spec/runtime/kernel.yaml, Gated, Loaded
    pub(super) fn reach(&self, tenure: &Tenure) -> Vec<Key> {
        let standing = || tenure.subject().map(Key::Account);
        match *self {
            Self::Gate(provider, gate) => std::iter::once(Key::On(provider))
                .chain(standing().filter(|_| gate == Gate::Admitted))
                .collect(),
            Self::Read {
                source: (provider, _),
                names,
            } => std::iter::once(Key::On(provider))
                .chain(
                    names
                        .into_iter()
                        .flat_map(|name| [Key::Account(name.clone()), Key::Of(name.clone())]),
                )
                .collect(),
            Self::EndUnread { provider, .. }
            | Self::GivenUp { provider, .. }
            | Self::Retired(provider) => vec![Key::On(provider)],
            Self::Stood { moved, named } => std::iter::once(Key::Turn)
                .chain(standing().filter(|_| named && !moved))
                .collect(),
            Self::Moved => vec![Key::Loaded],
        }
    }
}

impl Next {
    const fn stays(call: Call) -> Self {
        Self {
            call: Some(call),
            told: None,
            does: Does::Nothing,
        }
    }

    const fn tells(answer: CoreAnswer) -> Self {
        Self {
            call: None,
            told: Some(answer),
            does: Does::Nothing,
        }
    }
}

impl Call {
    /// docs/spec/runtime/kernel.yaml, Gated
    fn on(mut self, provider: u32) -> Self {
        self.request.stand = Stand::Provider { provider };
        self
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn named(mut self, subject: Subject) -> Self {
        self.subject = Some(Account::Named(subject));
        self
    }
}

/// docs/spec/runtime/kernel.yaml, Gated
pub(super) fn start(subject: Option<&Account>) -> Stage {
    Stage::Waits(match subject.and_then(Account::unread) {
        Some(_) => Until::Source,
        None => Until::Turn,
    })
}

/// docs/spec/runtime/kernel.yaml, Gated
pub(super) fn hold(until: Until, mut call: Call, facts: &Facts<'_>) -> Next {
    let does = if call.replicated && !facts.laid {
        Does::Lay
    } else {
        Does::Nothing
    };
    // docs/spec/runtime/kernel.yaml, Gated
    if call.subject.as_ref().and_then(Account::unread).is_none() {
        call.stage = Stage::Waits(until);
    }
    Next {
        call: Some(call),
        told: None,
        does,
    }
}

/// docs/spec/runtime/kernel.yaml, Gated
fn admit(mut call: Call, facts: &Facts<'_>) -> Call {
    if call.subject.is_none() && call.replicated {
        call.subject = facts.stand.standing_as(&call.request.stand);
    }
    call
}

/// docs/spec/runtime/kernel.yaml, Gated, Admitted
pub(super) fn judge(mut call: Call, facts: &Facts<'_>) -> Next {
    match verdict(facts.gates, facts.stand, &call.request.stand) {
        Verdict::Serve => match (&call.subject, crate::provider_of(&call.request.stand)) {
            (Some(Account::Unread { .. } | Account::Guessed { .. }), _) => {
                hold(Until::Turn, call, facts)
            }
            (Some(Account::Nobody), Some(_)) if facts.stand.identity.is_some() => {
                hold(Until::Gate, call, facts)
            }
            (Some(Account::Named(subject)), _) if !facts.stand.stands_as(subject) => {
                hold(Until::Account, call, facts)
            }
            _ => {
                call.stage = Stage::Waits(Until::Turn);
                Next::stays(admit(call, facts))
            }
        },
        Verdict::Wait => hold(Until::Gate, call, facts),
        Verdict::Left => match &call.subject {
            Some(Account::Named(_)) if call.replicated => hold(Until::Account, call, facts),
            _ => Next::tells(CoreAnswer::Left),
        },
        Verdict::Offline if facts.laid => hold(Until::Gate, admit(call, facts), facts),
        Verdict::Offline => Next::tells(offline()),
    }
}

/// docs/spec/runtime/kernel.yaml, Gated, Loaded
fn settle(loads: bool, call: Call, facts: &Facts<'_>) -> Next {
    if loads {
        Next::stays(call)
    } else {
        judge(call, facts)
    }
}

/// docs/spec/runtime/kernel.yaml, Gated; docs/spec/sync/auth/switch.yaml, Refused
fn sign_out(call: Call, spared: bool, ends: bool) -> Next {
    if !spared && (ends || call.subject.as_ref().and_then(Account::unread).is_some()) {
        Next::tells(signed_out())
    } else {
        Next::stays(call)
    }
}

/// docs/spec/runtime/kernel.yaml, Loaded
const fn loads(until: &Until) -> bool {
    matches!(until, Until::Loaded(_) | Until::Store)
}

/// docs/spec/runtime/kernel.yaml, Gated, Admitted
fn read(call: Call, source: (u32, u32), names: Option<&Subject>, facts: &Facts<'_>) -> Next {
    let Stage::Waits(until) = &call.stage else {
        return Next::stays(call);
    };
    let loads = loads(until);
    match (until, &call.subject) {
        (
            Until::Source,
            Some(Account::Unread {
                provider,
                generation,
            }),
        ) if (*provider, *generation) == source => match names {
            Some(name) => judge(call.named(name.clone()), facts),
            None => Next::tells(signed_out()),
        },
        (
            Until::Source,
            Some(Account::Guessed {
                provider,
                generation,
                subject,
            }),
        ) if (*provider, *generation) == source => {
            if names == Some(subject) {
                let subject = subject.clone();
                judge(call.named(subject), facts)
            } else {
                Next::tells(signed_out())
            }
        }
        (Until::Account, Some(Account::Named(subject))) if names == Some(subject) => {
            judge(call.on(source.0), facts)
        }
        (Until::Account | Until::Turn, _) => Next::stays(call),
        (_, Some(Account::Nobody)) if names.is_some() => Next::tells(signed_out()),
        (_, Some(Account::Named(subject))) => {
            let provider = crate::provider_of(&call.request.stand);
            if provider == Some(source.0) {
                match (facts.naming.get(subject), names) {
                    _ if names == Some(subject) => Next::stays(call),
                    (Some(&other), _) => settle(loads, call.on(other), facts),
                    (None, None) => Next::tells(signed_out()),
                    (None, Some(_)) => hold(Until::Account, call, facts),
                }
            } else if names == Some(subject)
                && loads
                && provider.is_some_and(|provider| !facts.gates.contains_key(&provider))
            {
                Next::stays(call.on(source.0))
            } else {
                Next::stays(call)
            }
        }
        _ => Next::stays(call),
    }
}

/// docs/spec/runtime/kernel.yaml, Gated, Admitted, Loaded
pub(super) fn door(call: Call, door: Door<'_>, facts: &Facts<'_>) -> Next {
    let Stage::Waits(until) = &call.stage else {
        return Next::stays(call);
    };
    let loads = loads(until);
    match door {
        Door::Gate(provider, gate) => match (until, &call.subject) {
            (Until::Turn, _) => judge(call, facts),
            (Until::Gate | Until::Source, _) if gate != Gate::Awaited => judge(call, facts),
            (Until::Account, Some(Account::Named(subject)))
                if gate == Gate::Admitted && facts.stand.stands_as(subject) =>
            {
                judge(call.on(provider), facts)
            }
            _ => Next::stays(call),
        },
        Door::Read { source, names } => read(call, source, names, facts),
        Door::EndUnread { nobody, .. } => {
            let spared = matches!(until, Until::Turn | Until::Account);
            let ends = nobody && matches!(call.subject, Some(Account::Nobody));
            sign_out(call, spared, ends)
        }
        Door::GivenUp { who, .. } => {
            let spared = matches!(until, Until::Turn);
            let ends =
                matches!(&call.subject, Some(Account::Named(subject)) if who == Some(subject));
            sign_out(call, spared, ends)
        }
        Door::Retired(_) => {
            let other = match &call.subject {
                Some(Account::Named(subject)) => facts.naming.get(subject).copied(),
                None => None,
                Some(_) => return Next::tells(signed_out()),
            };
            let call = match other {
                Some(other) => call.on(other),
                None => call,
            };
            settle(loads, call, facts)
        }
        Door::Stood { moved, named } => match (until, &call.subject) {
            (Until::Turn, _) if moved || named => judge(call, facts),
            (Until::Account, Some(Account::Named(subject)))
                if named
                    && !moved
                    && facts.stand.stands_as(subject)
                    && crate::provider_of(&call.request.stand).is_some() =>
            {
                judge(call, facts)
            }
            _ => Next::stays(call),
        },
        Door::Moved if loads => judge(call, facts),
        Door::Moved => Next::stays(call),
    }
}
