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
    let mut page = Vec::new();
    let mut used = 0;
    for node in nodes.drain(..) {
        let bytes = cost(&node);
        if bytes > budget {
            return Err(fault("response_limit"));
        }
        if page.len() == limits.page_size || used + bytes > budget {
            pages.push_back(json!({"type":"nodes","value":page}).to_string());
            page.clear();
            used = 0;
        }
        page.push(node);
        used += bytes;
    }
    pages.push_back(json!({"type":"nodes","value":page}).to_string());
    Ok(pages)
}

struct Pending {
    workspace: String,
    client: String,
    pages: Pages,
    expires: Instant,
}

impl Pending {
    fn bytes(&self) -> usize {
        self.pages.iter().map(String::capacity).sum::<usize>()
            + self.pages.capacity() * size_of::<String>()
            + self.workspace.capacity()
            + self.client.capacity()
            + size_of::<Self>()
            + 32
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
        let expires = Instant::now() + Duration::from_millis(policy.limits.ttl_ms as u64);
        self.take(
            Pending {
                workspace,
                client,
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
    #[test]
    fn oversized_last_item_rejects_the_whole_list() {
        let limits = Limits {
            page_size: 1,
            response_bytes: 16384,
            ..Limits::DEFAULT
        };
        let result = json!({"type":"nodes","value":[{"type":"document"},
            {"type":"entry","kind":"file","path":"x".repeat(9000),"depth":1}]});
        assert_eq!(split(result, limits).unwrap_err()["code"], "response_limit");
    }
}
