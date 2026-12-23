//! Event bus: numbered events, a replay buffer, and live fan-out.

use std::collections::VecDeque;
use std::sync::Mutex;

use norn_protocol::api::Event;
use serde_json::Value;
use tokio::sync::broadcast;

/// Events kept for clients that reconnect with `sinceSeq`.
const REPLAY_CAPACITY: usize = 10_000;
/// Per-subscriber live queue before it is marked as lagging.
const LIVE_CAPACITY: usize = 4_096;

pub struct EventBus {
    inner: Mutex<Inner>,
    tx: broadcast::Sender<Event>,
}

struct Inner {
    last_seq: u64,
    buffer: VecDeque<Event>,
}

pub struct Subscription {
    /// Buffered events after the requested seq, oldest first.
    pub replay: Vec<Event>,
    /// False if some requested events were already dropped from the buffer.
    pub replay_complete: bool,
    pub last_seq: u64,
    pub live: broadcast::Receiver<Event>,
}

impl EventBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(LIVE_CAPACITY);
        Self {
            inner: Mutex::new(Inner {
                last_seq: 0,
                buffer: VecDeque::new(),
            }),
            tx,
        }
    }

    pub fn publish(&self, topic: &str, data: Value) -> u64 {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.last_seq += 1;
        let event = Event {
            seq: inner.last_seq,
            topic: topic.to_owned(),
            data,
        };
        if inner.buffer.len() == REPLAY_CAPACITY {
            inner.buffer.pop_front();
        }
        inner.buffer.push_back(event.clone());
        // Sending under the lock keeps live order identical to seq order.
        let _ = self.tx.send(event);
        inner.last_seq
    }

    /// Subscribes atomically with respect to `publish`: no event can fall
    /// between the replay and the live stream.
    pub fn subscribe(&self, since_seq: Option<u64>) -> Subscription {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let live = self.tx.subscribe();
        let (replay, replay_complete) = match since_seq {
            None => (Vec::new(), true),
            Some(since) => {
                let oldest = inner.buffer.front().map_or(inner.last_seq + 1, |e| e.seq);
                // `since > last_seq` means the client saw a previous daemon run
                // (seq restarts at 0), so it has missed everything.
                let complete = since <= inner.last_seq && since + 1 >= oldest;
                let replay = inner.buffer.iter().filter(|e| e.seq > since).cloned().collect();
                (replay, complete)
            }
        };
        Subscription {
            replay,
            replay_complete,
            last_seq: inner.last_seq,
            live,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn replays_after_seq_and_streams_live() {
        let bus = EventBus::new();
        bus.publish("a", json!(1));
        bus.publish("b", json!(2));
        let mut sub = bus.subscribe(Some(1));
        assert!(sub.replay_complete);
        assert_eq!(sub.replay.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![2]);
        assert_eq!(sub.last_seq, 2);
        bus.publish("c", json!(3));
        assert_eq!(sub.live.try_recv().unwrap().seq, 3);
    }

    #[test]
    fn reports_gap_when_buffer_overflowed() {
        let bus = EventBus::new();
        for i in 0..(REPLAY_CAPACITY + 5) {
            bus.publish("x", json!(i));
        }
        let sub = bus.subscribe(Some(1));
        assert!(!sub.replay_complete);
        assert_eq!(sub.replay.len(), REPLAY_CAPACITY);
        assert!(bus.subscribe(None).replay_complete);
    }

    #[test]
    fn seq_from_previous_daemon_run_is_a_gap() {
        let bus = EventBus::new();
        bus.publish("x", json!(0));
        assert!(!bus.subscribe(Some(500)).replay_complete);
        assert!(bus.subscribe(Some(1)).replay_complete);
    }
}
