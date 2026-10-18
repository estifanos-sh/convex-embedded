pub(crate) struct Once<T> {
    send: Option<Box<dyn FnOnce(T) + Send>>,
    dropped: fn() -> T,
}

impl<T> Once<T> {
    pub(crate) fn new(send: Box<dyn FnOnce(T) + Send>, dropped: fn() -> T) -> Self {
        Self {
            send: Some(send),
            dropped,
        }
    }

    pub(crate) fn send(mut self, value: T) {
        if let Some(send) = self.send.take() {
            send(value);
        }
    }
}

impl<T> Drop for Once<T> {
    fn drop(&mut self) {
        if let Some(send) = self.send.take() {
            send((self.dropped)());
        }
    }
}
