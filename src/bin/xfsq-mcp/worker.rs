//! One isolated process per fresh evaluation. Only the supervisor owns cursors.
use crate::{
    ALLOCATOR, Event, Fault, fault,
    pages::{self, Pages},
    policy::{self, Limits, Policy},
    tools,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};
use xpath_over_fs::{QueryLimits, QueryOptions, structured};

#[derive(Serialize, Deserialize)]
struct Job {
    identity: file_id::FileId,
    limits: Limits,
    exclude: Vec<String>,
    xpath: String,
}

#[derive(Serialize, Deserialize)]
pub struct Answer {
    pub pages: Result<Pages, Fault>,
    pub metrics: Value,
}

fn execute(job: Job, root: &Path) -> Result<Answer, Fault> {
    let limits = job.limits;
    ALLOCATOR
        .set_limit(limits.worker_bytes)
        .map_err(|_| fault("worker"))?;
    let query = tools::compile(&job.xpath)?;
    if policy::inspect(root) != Ok(job.identity) {
        return Err(fault("workspace"));
    }
    let options = QueryOptions {
        limits: QueryLimits {
            max_depth: Some(limits.max_depth),
            max_entries: Some(limits.max_entries),
        },
        exclude: job.exclude.into_iter().map(Into::into).collect(),
        ..Default::default()
    };
    let report = structured::evaluate(&query, root, &options).map_err(|e| json!(e))?;
    let evaluation_peak = ALLOCATOR.max_allocated();
    let pages = pages::prepare(&report, limits);
    let worker_peak = ALLOCATOR.max_allocated();
    let metrics = json!({
        "directory_reads": report.stats.directory_reads,
        "metadata_reads": report.stats.metadata_reads,
        "peak_entries": report.stats.peak_retained_entries,
        "evaluation_peak_heap": evaluation_peak,
        "worker_peak_heap": worker_peak
    });
    Ok(Answer { pages, metrics })
}

pub fn run(root: &Path) -> io::Result<()> {
    let job: Job = serde_json::from_reader(io::stdin().lock().take(128 * 1024))?;
    // Keep an independent deadline even if the supervisor loses its client
    // or blocks writing a response to an unrelated request.
    let timeout = Duration::from_millis(job.limits.timeout_ms as u64);
    std::thread::Builder::new().spawn(move || {
        std::thread::sleep(timeout);
        std::process::exit(124);
    })?;
    serde_json::to_writer(io::stdout().lock(), &execute(job, root))?;
    Ok(())
}

/// An authorized query, running or waiting for its turn.
pub struct Query {
    pub id: Value,
    pub client: String,
    pub workspace: String,
    pub xpath: String,
    pub limits: Limits,
}

pub struct Active {
    pub query: Query,
    pub deadline: Instant,
    pub serial: u64,
    child: Child,
}

impl Drop for Active {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Active {
    pub fn spawn(
        query: Query,
        policy: &Policy,
        serial: u64,
        tx: SyncSender<Event>,
    ) -> io::Result<Self> {
        let binding = &policy.roots[&query.workspace];
        let deadline = Instant::now() + Duration::from_millis(query.limits.timeout_ms as u64);
        let payload = serde_json::to_vec(&Job {
            identity: binding.identity,
            limits: pages::worker_limits(query.limits, &query.workspace, &query.client),
            exclude: policy.exclude.clone(),
            xpath: query.xpath.clone(),
        })?;
        let child = Command::new(std::env::current_exe()?)
            .arg("--worker")
            .arg(&binding.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut active = Self {
            query,
            serial,
            deadline,
            child,
        };
        let mut input = active.child.stdin.take().unwrap();
        let output = active.child.stdout.take().unwrap();
        std::thread::Builder::new().spawn(move || {
            let sent = input.write_all(&payload);
            drop(input);
            // Bound even the private pipe before parsing the worker's reply.
            let mut data = Vec::new();
            let reply = sent
                .and_then(|_| output.take(24 << 20).read_to_end(&mut data))
                .ok()
                .and_then(|_| serde_json::from_slice(&data).ok())
                .unwrap_or_else(|| Err(fault("worker")));
            let _ = tx.send(Event::Done(serial, reply));
        })?;
        Ok(active)
    }
}
