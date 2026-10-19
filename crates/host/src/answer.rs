use binding::Reply;

use crate::runner::closed;

pub struct Answer(Option<Box<dyn FnOnce(Vec<u8>) + Send>>);

impl Answer {
    #[must_use]
    pub fn new(send: Box<dyn FnOnce(Vec<u8>) + Send>) -> Self {
        Self(Some(send))
    }

    pub fn send(mut self, reply: Vec<u8>) {
        if let Some(send) = self.0.take() {
            send(reply);
        }
    }

    #[must_use]
    pub fn closed() -> Vec<u8> {
        Reply::failed(&closed())
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        if let Some(send) = self.0.take() {
            send(Self::closed());
        }
    }
}
