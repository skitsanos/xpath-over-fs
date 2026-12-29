//! Opt-in local metadata server. One supervisor and at most one query process.
#![forbid(unsafe_code)]
mod pages;
mod policy;
mod protocol;
mod tools;
mod worker;

use policy::Policy;
use protocol::{Request, send, tool_result};
use serde_json::{Value, json};
use std::io;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};
use tools::Action;
use worker::{Active, Answer};

#[global_allocator]
static ALLOCATOR: cap::Cap<std::alloc::System> = cap::Cap::new(std::alloc::System, usize::MAX);

type Fault = Value;
fn fault(code: &str) -> Fault {
    let message = match code {
        "input" => "Invalid tool arguments or a limit exceeds host policy",
        "workspace" => "Workspace unavailable or changed",
        "cursor" => "Cursor expired, invalid or already used",
        "busy" => "A query is already running",
        "timeout" => "Execution deadline exceeded",
        "worker" => "Query worker failed or exhausted its heap budget",
        "query_limit" => "XPath byte limit exceeded",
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
    let mut serial = 0;
    loop {
        store.expire();
        let mut wait = Duration::from_millis(250);
        if let Some(task) = &active {
            let left = task.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let id = task.id.clone();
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
                if Instant::now() >= task.deadline {
                    send(tool_result(&task.id, Err(fault("timeout"))), &policy)?;
                    continue;
                }
                let answer = outcome.and_then(|data| {
                    if policy.metrics {
                        eprintln!("{}", data.metrics)
                    }
                    store.first(
                        task.workspace.clone(),
                        task.client.clone(),
                        data.pages,
                        &policy,
                    )
                });
                send(tool_result(&task.id, answer), &policy)?;
                continue;
            }
        };
        let response = match protocol::dispatch(&frame, &policy) {
            Request::Ignore => continue,
            Request::Cancel(id) => {
                if active.as_ref().is_some_and(|t| &t.id == id) {
                    active = None
                }
                continue;
            }
            Request::Reply(message) => message,
            Request::Call { id, client, action } => {
                let answer = match action {
                    Action::Answer(value) => Ok(value),
                    Action::Resume(token) => store.resume(token, &client, &policy),
                    Action::Query(..) if active.is_some() => Err(fault("busy")),
                    Action::Query(workspace, xpath, limits) => {
                        serial += 1;
                        let job = worker::Request {
                            binding: &policy.roots[workspace],
                            xpath,
                            limits,
                        };
                        match Active::spawn(id.clone(), client, workspace, serial, job, tx.clone())
                        {
                            Ok(task) => {
                                active = Some(task);
                                continue;
                            }
                            Err(_) => Err(fault("worker")),
                        }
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
    let Some(policy) = Policy::parse(args) else {
        eprintln!(
            "Invalid workspace or limit. Usage: xfsq-mcp --workspace ID ABSOLUTE_DIRECTORY ... [--limit KEY=N] [--metrics]"
        );
        return 2.into();
    };
    match serve(policy) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}
