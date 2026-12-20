//! A reported keys state as one text, which `paired.rs` counts as `keys.state`'s answer.

use binding::KeysState;

/// A reported state as one text: a refusal as `refused` and its code and refusal, as
/// `keys.state`'s answer is counted.
pub(super) fn stated(state: KeysState) -> String {
    match state {
        KeysState::Keyless => "keyless".to_owned(),
        KeysState::Loading => "loading".to_owned(),
        KeysState::Pending => "pending".to_owned(),
        KeysState::Refused { code, refusal } => match refusal {
            Some(refusal) => format!("refused {code} {refusal}"),
            None => format!("refused {code}"),
        },
        KeysState::Locked => "locked".to_owned(),
        KeysState::Unlocked => "unlocked".to_owned(),
    }
}
