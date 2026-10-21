use binding::{Message, Reply};

use crate::runner::closed;

pub struct Answer(Option<Box<dyn FnOnce(Message) + Send>>);

impl Answer {
    #[must_use]
    pub fn new(send: Box<dyn FnOnce(Message) + Send>) -> Self {
        Self(Some(send))
    }

    pub fn send(mut self, reply: impl Into<Message>) {
        if let Some(send) = self.0.take() {
            send(reply.into());
        }
    }

    #[must_use]
    pub fn closed() -> Message {
        Reply::failed(&closed()).into()
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        if let Some(send) = self.0.take() {
            send(Self::closed());
        }
    }
}
