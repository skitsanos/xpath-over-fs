//! Prepare every page before publication. Retain only compact, owned result JSON.
use crate::policy::{Limits, Policy};
use crate::{Fault, fault};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};
use xpath_over_fs::structured::Report;

pub type Pages = VecDeque<String>;

// Allow for the JSON-RPC envelope, a bounded request ID, a cursor, the text
// block and its escaping. The transport also checks the actual encoded line.
const OVERHEAD: usize = 1024;

fn cost(value: &Value) -> usize {
    let encoded = value.to_string();
    encoded.len() + json!(encoded).to_string().len()
}

// Reserve the cursor key and its binding in the per-query budget sent to
// the worker. Other live cursors may expire during evaluation, so only the
// supervisor can enforce the aggregate limit when publishing a page.
fn binding_bytes(workspace: usize, client: usize) -> usize {
    size_of::<Pending>() + 32 + workspace + client
}

pub fn worker_limits(mut limits: Limits, workspace: &str, client: &str) -> Limits {
    limits.retained_bytes = limits
        .retained_bytes
        .saturating_sub(binding_bytes(workspace.len(), client.len()));
    limits
}

pub fn prepare(report: &Report, limits: Limits) -> Result<Pages, Fault> {
    if report.node_count().is_some_and(|n| n > limits.max_results) {
        return Err(fault("result_limit"));
    }
    let result = serde_json::to_value(report.result()).map_err(|_| fault("worker"))?;
    split(result, limits)
}

fn split(mut result: Value, limits: Limits) -> Result<Pages, Fault> {
    let budget = limits.response_bytes - OVERHEAD;
    let Some(nodes) = result["value"].as_array_mut() else {
        if cost(&result) > budget {
            return Err(fault("response_limit"));
        }
        return Ok(VecDeque::from([result.to_string()]));
    };
    let mut pages = VecDeque::new();
    // Serialized page lengths and occupied slots are a lower bound on
    // supervisor storage. The first page never enters the cursor store.
    let mut retained = 0;
    let mut finish = |page: &Vec<Value>| {
        let encoded = json!({"type":"nodes","value":page}).to_string();
        if !pages.is_empty() {
            retained += encoded.len() + size_of::<String>();
        }
        if retained <= limits.retained_bytes {
            pages.push_back(encoded);
        }
        retained > limits.retained_bytes
    };
    let mut page = Vec::new();
    let mut overflow = false;
    let mut used = 0;
    for node in nodes.drain(..) {
        let bytes = cost(&node);
        if bytes > budget {
            return Err(fault("response_limit"));
        }
        // Continue checking individual items after overflow so a later
        // response_limit retains precedence without building more pages.
        if overflow {
            continue;
        }
        if page.len() == limits.page_size || used + bytes > budget {
            overflow = finish(&page);
            page.clear();
            used = 0;
        }
        page.push(node);
        used += bytes;
    }
    if overflow || finish(&page) {
        return Err(fault("retention_limit"));
    }
    Ok(pages)
}

struct Pending {
    workspace: String,
    client: String,
    pages: Pages,
    string_bytes: usize,
    expires: Instant,
}

#[cfg(test)]
thread_local! {
    static CAPACITY_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn page_capacity(page: &String) -> usize {
    #[cfg(test)]
    CAPACITY_READS.set(CAPACITY_READS.get() + 1);
    page.capacity()
}

impl Pending {
    fn bytes(&self) -> usize {
        self.string_bytes
            + self.pages.capacity() * size_of::<String>()
            + binding_bytes(self.workspace.capacity(), self.client.capacity())
    }
}

#[derive(Default)]
pub struct Store(HashMap<String, Pending>);

impl Store {
    pub fn expire(&mut self) {
        let now = Instant::now();
        self.0.retain(|_, p| p.expires > now);
    }

    pub fn first(
        &mut self,
        workspace: String,
        client: String,
        pages: Pages,
        policy: &Policy,
    ) -> Result<Value, Fault> {
        self.expire();
        if pages.len() > 1
            && crate::protocol::continuation_bytes(&client) > policy.limits.request_bytes
        {
            return Err(fault("request_limit"));
        }
        let expires = Instant::now() + Duration::from_millis(policy.limits.ttl_ms as u64);
        self.take(
            Pending {
                workspace,
                client,
                // Page strings are immutable. Queue capacity may shrink independently.
                string_bytes: pages.iter().map(page_capacity).sum(),
                pages,
                expires,
            },
            policy,
        )
    }

    pub fn resume(&mut self, token: &str, client: &str, policy: &Policy) -> Result<Value, Fault> {
        self.expire();
        let Some(p) = self.0.get(token) else {
            return Err(fault("cursor"));
        };
        if p.client != client {
            return Err(fault("cursor"));
        }
        let pending = self.0.remove(token).unwrap();
        self.take(pending, policy)
    }

    fn take(&mut self, mut pending: Pending, policy: &Policy) -> Result<Value, Fault> {
        if !policy.roots.contains_key(&pending.workspace) {
            return Err(fault("workspace"));
        }
        let page = pending.pages.pop_front().ok_or_else(|| fault("worker"))?;
        pending.string_bytes -= page_capacity(&page);
        let result: Value = serde_json::from_str(&page).map_err(|_| fault("worker"))?;
        let mut response = json!({"version":1,"result":result,"complete":pending.pages.is_empty()});
        if !pending.pages.is_empty() {
            // A consumed page must release its reserved queue space too.
            if pending.pages.len() <= pending.pages.capacity() / 2 {
                pending.pages.shrink_to_fit();
            }
            let retained = self.0.values().map(Pending::bytes).sum::<usize>();
            if self.0.len() >= policy.limits.cursors
                || pending.bytes() + retained > policy.limits.retained_bytes
            {
                return Err(fault("retention_limit"));
            }
            let mut random = [0u8; 16];
            getrandom::fill(&mut random).map_err(|_| fault("worker"))?;
            let token = format!("{:032x}", u128::from_be_bytes(random));
            response["cursor"] = json!(token);
            self.0.insert(token, pending);
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_bytes(store: &Store) -> usize {
        store
            .0
            .values()
            .map(|p| {
                let expected = p.pages.iter().map(String::capacity).sum::<usize>()
                    + p.pages.capacity() * size_of::<String>()
                    + size_of::<Pending>()
                    + 32
                    + p.workspace.capacity()
                    + p.client.capacity();
                assert_eq!(p.bytes(), expected);
                expected
            })
            .sum()
    }

    #[test]
    fn accounting_is_incremental_across_shrinks_expiry_and_refusals() {
        let dir = tempfile::tempdir().unwrap();
        let path = if cfg!(windows) {
            std::path::absolute(dir.path()).unwrap()
        } else {
            dir.path().canonicalize().unwrap()
        };
        let args = ["--workspace".into(), "data".into(), path.into_os_string()];
        let crate::policy::Startup::Serve(mut policy) = Policy::parse(args.into_iter()).unwrap()
        else {
            unreachable!()
        };
        let mut store = Store::default();
        let start = |store: &mut Store, policy: &Policy| {
            let pages = (0..129)
                .map(|i| {
                    let mut page = String::with_capacity(64 + i);
                    page.push_str("{}");
                    page
                })
                .collect();
            store.first("data".into(), "null".into(), pages, policy)
        };
        let parked = start(&mut store, &policy).unwrap();
        let bytes = check_bytes(&store);
        policy.limits.retained_bytes = bytes * 2 - 1;
        assert_eq!(
            start(&mut store, &policy).unwrap_err()["code"],
            "retention_limit"
        );
        assert_eq!(check_bytes(&store), bytes);
        policy.limits.retained_bytes += 1;
        let mut reply = start(&mut store, &policy).unwrap();
        assert_eq!(check_bytes(&store), 2 * bytes);
        CAPACITY_READS.set(0);
        for i in 1..129 {
            let key = reply["cursor"].as_str().unwrap();
            assert_eq!(
                store.resume(key, "foreign", &policy).unwrap_err()["code"],
                "cursor"
            );
            let next = store.resume(key, "null", &policy).unwrap();
            assert_eq!(
                store.resume(key, "null", &policy).unwrap_err()["code"],
                "cursor"
            );
            assert_eq!(CAPACITY_READS.get(), i);
            assert!(check_bytes(&store) >= bytes);
            reply = next;
        }
        assert_eq!(reply["complete"], true);
        assert_eq!(check_bytes(&store), bytes);
        let key = parked["cursor"].as_str().unwrap();
        store.0.get_mut(key).unwrap().expires = Instant::now();
        store.expire();
        assert_eq!(check_bytes(&store), 0);
    }

    #[test]
    fn worker_counts_escaped_continuations_and_queue_slots_only() {
        let node = json!({"type":"entry","path":"\t\"\\"});
        let pair = json!({"type":"nodes","value":[node,node]});
        let page = json!({"type":"nodes","value":[node]});
        let policy = Limits {
            page_size: 1,
            retained_bytes: page.to_string().len()
                + size_of::<String>()
                + size_of::<Pending>()
                + 32
                + 8,
            ..Limits::DEFAULT
        };
        let mut limits = worker_limits(policy, "data", "null");
        assert_eq!(split(pair.clone(), limits).unwrap().len(), 2);
        limits.retained_bytes -= 1;
        assert_eq!(split(pair, limits).unwrap_err()["code"], "retention_limit");
        limits = worker_limits(
            Limits {
                retained_bytes: 1,
                ..policy
            },
            "data",
            "null",
        );
        assert_eq!(limits.retained_bytes, 0);
        assert_eq!(split(page, limits).unwrap().len(), 1);
        assert!(split(json!({"type":"number","value":1}), limits).is_ok());
    }

    #[test]
    fn oversized_last_item_rejects_the_whole_list() {
        let limits = Limits {
            page_size: 1,
            retained_bytes: 1,
            response_bytes: 16384,
            ..Limits::DEFAULT
        };
        let result = json!({"type":"nodes","value":[{"type":"document"},{"type":"document"},{"type":"document"},
            {"type":"entry","kind":"file","path":"x".repeat(9000),"depth":1}]});
        assert_eq!(split(result, limits).unwrap_err()["code"], "response_limit");
    }
}
