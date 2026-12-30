//! Opt-in local metadata server. One supervisor and at most one query process.
#![forbid(unsafe_code)]
mod numbers;
mod pages;
mod policy;
mod protocol;
mod tools;
mod worker;

use policy::{Policy, Startup};
use protocol::{Request, send, tool_result};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};
use tools::Action;
use worker::{Active, Answer, Query};

#[global_allocator]
static ALLOCATOR: cap::Cap<std::alloc::System> = cap::Cap::new(std::alloc::System, usize::MAX);

type Fault = Value;
fn fault(code: &str) -> Fault {
    let message = match code {
        "input" => "Invalid tool arguments or a limit exceeds host policy",
        "workspace" => "Workspace unavailable or changed",
        "cursor" => "Cursor expired, invalid or already used",
        "busy" => "Too many queries are waiting",
        "timeout" => "Execution deadline exceeded",
        "worker" => "Query worker failed or exhausted its heap budget",
        "query_limit" => "XPath byte limit exceeded",
        "request_limit" => "Continuation cannot fit the request byte limit",
        "result_limit" => "Result count limit exceeded",
        "retention_limit" => "Continuation storage limit exceeded",
        "response_limit" => "An item exceeds the response budget",
        _ => "Execution failed",
    };
    json!({"code":code,"message":message})
}

enum Event {
    Frame(Result<Value, Value>),
    Done(u64, Result<Answer, Fault>),
    Close,
}

fn serve(policy: Policy) -> io::Result<()> {
    let (tx, rx) = mpsc::sync_channel(4);
    let incoming = tx.clone();
    let limit = policy.limits.request_bytes;
    std::thread::Builder::new().spawn(move || {
        let mut reader = io::stdin().lock();
        while let Ok(Some(message)) = protocol::read(&mut reader, limit) {
            if incoming.send(Event::Frame(message)).is_err() {
                return;
            }
        }
        let _ = incoming.send(Event::Close);
    })?;
    let mut store = pages::Store::default();
    let mut active: Option<Active> = None;
    let mut waiting: VecDeque<Query> = VecDeque::new();
    let mut serial = 0;
    loop {
        // One worker at a time, in arrival order. The deadline starts here.
        while active.is_none()
            && let Some(query) = waiting.pop_front()
        {
            serial += 1;
            let id = query.id.clone();
            match Active::spawn(query, &policy, serial, tx.clone()) {
                Ok(task) => active = Some(task),
                Err(_) => send(tool_result(&id, Err(fault("worker"))), &policy)?,
            }
        }
        store.expire();
        let mut wait = Duration::from_millis(250);
        if let Some(task) = &active {
            let left = task.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let id = task.query.id.clone();
                active = None;
                send(tool_result(&id, Err(fault("timeout"))), &policy)?;
                continue;
            }
            wait = wait.min(left);
        }
        let frame = match rx.recv_timeout(wait) {
            Err(RecvTimeoutError::Timeout) => continue,
            Err(_) | Ok(Event::Close) => return Ok(()),
            Ok(Event::Frame(Ok(frame))) => frame,
            Ok(Event::Frame(Err(error))) => {
                send(error, &policy)?;
                continue;
            }
            Ok(Event::Done(n, outcome)) => {
                if active.as_ref().is_none_or(|t| t.serial != n) {
                    continue;
                }
                let task = active.take().unwrap();
                let query = &task.query;
                let answer = if Instant::now() >= task.deadline {
                    Err(fault("timeout"))
                } else {
                    outcome.and_then(|data| {
                        if policy.metrics {
                            eprintln!("{}", data.metrics)
                        }
                        let (workspace, client) = (query.workspace.clone(), query.client.clone());
                        store.first(workspace, client, data.pages?, &policy)
                    })
                };
                send(tool_result(&query.id, answer), &policy)?;
                continue;
            }
        };
        let response = match protocol::dispatch(&frame, &policy) {
            Request::Ignore => continue,
            Request::Cancel(id) => {
                waiting.retain(|query| &query.id != id);
                if active.as_ref().is_some_and(|t| &t.query.id == id) {
                    active = None
                }
                continue;
            }
            Request::Reply(message) => message,
            Request::Call { id, client, action } => {
                let answer = match action {
                    Action::Answer(value) => Ok(value),
                    Action::Resume(token) => store.resume(token, &client, &policy),
                    Action::Query(..)
                        if active.is_some() && waiting.len() >= policy.limits.queue =>
                    {
                        Err(fault("busy"))
                    }
                    Action::Query(workspace, xpath, limits) => {
                        waiting.push_back(Query {
                            id,
                            client,
                            workspace: workspace.into(),
                            xpath: xpath.into(),
                            limits,
                        });
                        continue;
                    }
                };
                tool_result(&id, answer)
            }
        };
        send(response, &policy)?;
    }
}

fn main() -> std::process::ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|arg| arg == "--worker") {
        return if args
            .nth(1)
            .is_some_and(|root| worker::run(root.as_ref()).is_ok())
        {
            std::process::ExitCode::SUCCESS
        } else {
            std::process::ExitCode::FAILURE
        };
    }
    let policy = match Policy::parse(args) {
        Ok(Startup::Serve(policy)) => policy,
        Ok(Startup::Print(text)) => {
            return match io::stdout().write_all(text.as_bytes()) {
                Ok(()) => std::process::ExitCode::SUCCESS,
                Err(_) => std::process::ExitCode::FAILURE,
            };
        }
        Err(reason) => {
            eprintln!("xfsq-mcp: {reason}\nRun xfsq-mcp --help for usage.");
            return 2.into();
        }
    };
    match serve(policy) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}
