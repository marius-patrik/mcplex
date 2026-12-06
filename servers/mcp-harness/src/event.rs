use tokio::sync::broadcast;

use crate::store::TaskEvent;

/// In-process fan-out for task events. The store is the durable log; this is
/// only the live tail used by A2A SSE and ACP session updates.
#[derive(Clone)]
pub struct EventHub {
    tx: broadcast::Sender<TaskEvent>,
}

impl Default for EventHub {
    fn default() -> Self {
        Self::new()
    }
}

impl EventHub {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(256);
        Self { tx }
    }

    pub fn publish(&self, event: TaskEvent) {
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<TaskEvent> {
        self.tx.subscribe()
    }
}
