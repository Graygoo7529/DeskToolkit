use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

type Call = (String, String, Value);
type Key = (String, String);

/// One collector per socket. Never dispatch a partial, cancelled or replayed response.
#[derive(Default)]
pub(super) struct Batches {
    current: HashMap<String, String>,
    seen: HashSet<String>,
    pending: HashMap<Key, (Instant, Vec<Call>)>,
    retired: HashSet<Key>,
}

impl Batches {
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub fn expire(&mut self, now: Instant) -> bool {
        let before = self.pending.len();
        self.pending.retain(|key, (at, _)| {
            if now.saturating_duration_since(*at) >= Duration::from_secs(15) {
                self.retired.insert(key.clone());
                false
            } else {
                true
            }
        });
        before != self.pending.len()
    }

    pub fn accept(&mut self, evt: &Value) -> Option<Vec<Call>> {
        let inner = &evt["event"];
        let ty = inner["type"].as_str()?;
        let delegation = evt["delegation_id"].as_str().unwrap_or("").to_owned();
        let id = inner["response"]["id"]
            .as_str()
            .or_else(|| inner["response_id"].as_str());
        if ty == "response.created" {
            self.current.insert(delegation, id?.to_owned());
            return None;
        }
        let resp = id
            .or_else(|| self.current.get(&delegation).map(String::as_str))
            .unwrap_or("")
            .to_owned();
        let key = (delegation, resp);
        if self.retired.contains(&key) {
            return None;
        }
        match ty {
            "response.output_item.done" if inner["item"]["type"] == "function_call" => {
                let item = &inner["item"];
                let call = item["call_id"].as_str().filter(|id| !id.is_empty())?;
                let name = item["name"].as_str().filter(|s| !s.is_empty())?;
                if self.seen.insert(call.into()) {
                    let args = serde_json::from_str(item["arguments"].as_str().unwrap_or("{}"))
                        .unwrap_or(Value::Null);
                    self.pending
                        .entry(key)
                        .or_insert_with(|| (Instant::now(), vec![]))
                        .1
                        .push((call.into(), name.into(), args));
                }
                None
            }
            "response.completed"
            | "response.done"
            | "response.failed"
            | "response.incomplete"
            | "response.cancelled" => {
                self.retired.insert(key.clone());
                let (_, calls) = self.pending.remove(&key)?;
                (matches!(ty, "response.completed" | "response.done")
                    && inner["response"]["status"]
                        .as_str()
                        .is_none_or(|s| s == "completed"))
                .then_some(calls)
            }
            _ => None,
        }
    }
}

#[test]
fn interleaved_delayed_and_duplicate_calls_are_isolated() {
    use serde_json::json;
    let call = |r: &str, c: &str| json!({"event":{"type":"response.output_item.done","response_id":r,"item":{"type":"function_call","name":"inspect","call_id":c}}});
    let done = |r: &str| json!({"event":{"type":"response.completed","response":{"id":r}}});
    let mut b = Batches::default();
    b.accept(&call("1", "a"));
    assert!(!b.expire(Instant::now() + Duration::from_millis(500)));
    b.accept(&call("2", "x"));
    b.accept(&call("1", "a"));
    b.accept(&call("1", "b"));
    assert_eq!(b.accept(&done("1")).unwrap().len(), 2);
    assert!(b.accept(&done("1")).is_none());
    assert!(b.expire(Instant::now() + Duration::from_secs(16)));
    assert!(b.accept(&done("2")).is_none());
}
