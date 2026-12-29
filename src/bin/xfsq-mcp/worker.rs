//! One isolated process per fresh evaluation. Only the supervisor owns cursors.
use crate::{
    ALLOCATOR, Event, Fault, fault,
    pages::{self, Pages},
    policy::{self, Binding, Limits},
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
    xpath: String,
}

#[derive(Serialize, Deserialize)]
pub struct Answer {
    pub pages: Pages,
    pub metrics: Value,
}

fn execute(job: Job, root: &Path) -> Result<Answer, Fault> {
    let limits = job.limits;
    ALLOCATOR
        .set_limit(limits.worker_bytes)
        .map_err(|_| fault("worker"))?;
    let query = tools::compile(&job.xpath)?;
    if policy::inspect(root) != Some(job.identity) {
        return Err(fault("workspace"));
    }
    let options = QueryOptions {
        limits: QueryLimits {
            max_depth: Some(limits.max_depth),
            max_entries: Some(limits.max_entries),
        },
        ..Default::default()
    };
    let report = structured::evaluate(&query, root, &options).map_err(|e| json!(e))?;
    let result = serde_json::to_value(report.result()).map_err(|_| fault("worker"))?;
    let pages = pages::prepare(result, limits)?;
    let metrics = json!({"directory_reads":report.stats.directory_reads,"metadata_reads":report.stats.metadata_reads,
        "peak_entries":report.stats.peak_retained_entries,"worker_peak_heap":ALLOCATOR.max_allocated()});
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

pub struct Active {
    pub id: Value,
    pub client: String,
    pub workspace: String,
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
        id: Value,
        client: String,
        workspace: &str,
        serial: u64,
        job: Request<'_>,
        tx: SyncSender<Event>,
    ) -> io::Result<Self> {
        let deadline = Instant::now() + Duration::from_millis(job.limits.timeout_ms as u64);
        let payload = serde_json::to_vec(&Job {
            identity: job.binding.identity,
            limits: job.limits,
            xpath: job.xpath.into(),
        })?;
        let child = Command::new(std::env::current_exe()?)
            .arg("--worker")
            .arg(&job.binding.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut active = Self {
            id,
            client,
            workspace: workspace.into(),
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

pub struct Request<'a> {
    pub binding: &'a Binding,
    pub xpath: &'a str,
    pub limits: Limits,
}
