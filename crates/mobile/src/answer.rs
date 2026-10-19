use binding::Reply;

use crate::runner::closed;

pub(crate) struct Answer(Option<Box<dyn FnOnce(Vec<u8>) + Send>>);

impl Answer {
    pub(crate) fn new(send: Box<dyn FnOnce(Vec<u8>) + Send>) -> Self {
        Self(Some(send))
    }

    pub(crate) fn send(mut self, reply: Vec<u8>) {
        if let Some(send) = self.0.take() {
            send(reply);
        }
    }

    pub(crate) fn closed() -> Vec<u8> {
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
