//! Coalescing, single-consumer capture notifications. A blocked or slow UI
//! has at most one message in flight; snapshots are read at dispatch time.
use crate::app::Msg;
use iced::{
    Subscription,
    futures::{stream, task::AtomicWaker},
};
use std::{
    hash::{Hash, Hasher},
    sync::{
        Arc,
        atomic::{AtomicU8, AtomicU64, Ordering},
    },
    task::Poll,
};
const IDLE: u8 = 0;
const READY: u8 = 1;
const QUEUED: u8 = 2;
#[derive(Clone)]
pub struct Events(Arc<State>);
struct State {
    id: u64,
    pending: AtomicU8,
    receiver: AtomicWaker,
}
impl Hash for Events {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.id().hash(h)
    }
}
impl Events {
    pub fn new() -> Self {
        static GENERATION: AtomicU64 = AtomicU64::new(1);
        Self(Arc::new(State {
            id: GENERATION.fetch_add(1, Ordering::Relaxed),
            pending: AtomicU8::new(IDLE),
            receiver: AtomicWaker::new(),
        }))
    }
    pub fn id(&self) -> u64 {
        self.0.id
    }
    // Call while holding the snapshot lock to make publication and the
    // corresponding acknowledgment indivisible to the capturing thread.
    pub fn publish(&self) {
        if self
            .0
            .pending
            .compare_exchange(IDLE, READY, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            self.0.receiver.wake()
        }
    }
    pub fn consumed(&self) {
        self.0.pending.store(IDLE, Ordering::Release)
    }
    pub fn subscription(&self) -> Subscription<Msg> {
        Subscription::run_with(self.clone(), |e| {
            let sink = e.clone();
            stream::poll_fn(move |cx| {
                sink.0.receiver.register(cx.waker());
                if sink
                    .0
                    .pending
                    .compare_exchange(READY, QUEUED, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    Poll::Ready(Some(Msg::Capture(sink.id())))
                } else {
                    Poll::Pending
                }
            })
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use iced::{
        advanced::subscription::into_recipes,
        futures::{FutureExt, StreamExt},
    };
    #[test]
    fn pre_subscription_and_slow_consumers_coalesce_until_ack() {
        let bus = Events::new();
        let mut stream = into_recipes(bus.subscription())
            .pop()
            .unwrap()
            .stream(Box::pin(stream::empty()));
        bus.publish();
        assert!(
            matches!(stream.next().now_or_never(),Some(Some(Msg::Capture(id))) if id==bus.id())
        );
        for _ in 0..500 {
            bus.publish()
        }
        assert!(stream.next().now_or_never().is_none());
        bus.consumed();
        assert!(stream.next().now_or_never().is_none());
        bus.publish();
        assert!(
            matches!(stream.next().now_or_never(),Some(Some(Msg::Capture(id))) if id==bus.id())
        );
        assert_ne!(Events::new().id(), bus.id());
    }
}
