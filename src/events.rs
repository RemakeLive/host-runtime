//! Bounded subscriber queues. A lagged subscriber can resync instead of replaying mutations.
use serde_json::{json, Value};
use tokio::sync::broadcast;
#[derive(Clone)]
pub struct Events(broadcast::Sender<Value>);
impl Events {
    pub fn new(capacity: usize) -> Self {
        Self(broadcast::channel(capacity).0)
    }
    pub fn emit(&self, topic: &str, data: Value) {
        let _ = self
            .0
            .send(json!({"jsonrpc":"2.0","method":"event","params":{"topic":topic,"data":data}}));
    }
    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.0.subscribe()
    }
}
pub fn gap(lost: u64) -> Value {
    json!({"jsonrpc":"2.0","method":"event.gap","params":{"lost":lost,"resync":true}})
}
