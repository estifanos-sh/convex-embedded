//! A note held whole on a hosted watch, for the measures that write one.

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// A note another client creates, held whole on the device's hosted watch with its first page
/// pulled: its id.
pub(super) fn held(driven: &mut Driven, socket: &mut Socket) -> Result<String, String> {
    socket.answer(driven)?;
    let created = socket.write("notes:create", &serde_json::json!({}))?;
    let id = created
        .as_str()
        .ok_or_else(|| format!("notes:create answered {created}"))?
        .to_owned();
    watched(driven, socket, &id)?;
    Ok(id)
}

/// The note `id` held whole on the device's hosted watch with its first page pulled.
pub(super) fn watched(driven: &mut Driven, socket: &mut Socket, id: &str) -> Result<(), String> {
    driven.drive(vec![CoreInput::Watch {
        watch: 1,
        provider: 0,
        request: request(
            CallKind::Query,
            "notes:whole",
            &object(&[("id", Value::String(id.to_owned()))]),
        ),
        hosted: true,
    }])?;
    socket.answer(driven)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(driven)?;
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    Ok(())
}
