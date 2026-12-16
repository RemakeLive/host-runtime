use serde_json::{json, Value};
pub async fn invoke(host: &impl crate::Dispatch, method: &str, params: Value) -> Value {
    host.dispatch(json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
        .await
}
