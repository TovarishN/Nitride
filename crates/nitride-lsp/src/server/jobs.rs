//! Main-thread ownership, freshness barriers and one outstanding worker ticket.
use super::*;
use crate::background::{Completion, Job, Outcome, Stamp, Worker};
use std::sync::atomic::{AtomicBool, Ordering};

const REQUEST_CANCELLED: i64 = -32800;
const CONTENT_MODIFIED: i64 = -32801;
const SERVER_CANCELLED: i64 = -32802;
const INTERNAL_ERROR: i64 = -32603;
const MAX_WAITING: usize = 256;

struct Active {
    ticket: u64,
    uri: String,
    stamp: Stamp,
    cancelled: Arc<AtomicBool>,
    disk: bool,
}
struct Waiting {
    message: Value,
    target: Option<String>,
    stamp: Option<Stamp>,
    revision: u64,
}
#[derive(Default)]
pub(super) struct State {
    pub worker: Option<Worker>,
    active: Option<Active>,
    epochs: HashMap<String, u64>,
    workspace: u64,
    revision: u64,
    ticket: u64,
    waiting: Vec<Waiting>,
    shutdown_id: Option<Value>,
    exit_after_shutdown: bool,
    pub exit_ready: bool,
}
impl State {
    fn changed(&mut self) -> u64 {
        self.revision = self
            .revision
            .checked_add(1)
            .expect("analysis generation capacity");
        self.revision
    }
    pub fn cancel_active(&self) {
        if let Some(active) = &self.active {
            active.cancelled.store(true, Ordering::Relaxed);
        }
    }
}

impl<W: Write> Server<W> {
    pub(super) fn cancel_disk_job(&self, uri: &str) {
        if self
            .jobs
            .active
            .as_ref()
            .is_some_and(|a| a.disk && a.uri == uri)
        {
            self.jobs.cancel_active();
        }
    }

    fn stamp(&self, uri: &str) -> Option<Stamp> {
        self.documents.contains_key(uri).then(|| Stamp {
            document: *self.jobs.epochs.get(uri).unwrap_or(&0),
            workspace: self.jobs.workspace,
        })
    }
    pub(super) fn changed_program(&mut self, uri: &str) -> io::Result<()> {
        let Some(path) = uri::to_path(uri) else {
            return Ok(());
        };
        let Some(config) = crate::program::config_path(&self.registry) else {
            return Ok(());
        };
        let config_uri = crate::uri::from_path(&config);
        if !config.exists()
            && !self.documents.contains_key(&config_uri)
            && !self.analyses.values().any(|a| a.group.is_some())
            && !crate::registry::same_file(&config, &path)
        {
            return Ok(());
        }
        let buffers = self.buffers();
        let config_changed = crate::program::config_path(&self.registry)
            .is_some_and(|config| crate::registry::same_file(&config, &path));
        let members =
            crate::program::members(&self.registry, &|p| buffers.get(p)).unwrap_or_default();
        if !config_changed
            && !self.analyses.values().any(|a| {
                a.group
                    .as_ref()
                    .is_some_and(|g| g.files.iter().any(|f| crate::registry::same_file(f, &path)))
            })
            && !members
                .iter()
                .any(|member| crate::registry::same_file(member, &path))
        {
            return Ok(());
        }
        let affected: Vec<_> = self
            .documents
            .keys()
            .filter(|candidate| {
                if *candidate == uri {
                    return config_changed;
                }
                let candidate_path = document_path(candidate);
                members
                    .iter()
                    .any(|member| crate::registry::same_file(member, &candidate_path))
                    || ((config_changed || members.is_empty())
                        && self
                            .analyses
                            .get(*candidate)
                            .is_some_and(|a| a.group.is_some()))
            })
            .cloned()
            .collect();
        for affected in affected {
            self.pending.insert(affected.clone());
            self.changed_document(&affected)?;
            self.schedule_document(&affected);
        }
        Ok(())
    }

    pub(super) fn changed_document(&mut self, uri: &str) -> io::Result<()> {
        self.navigation_grammars.clear();
        self.cancel_projections(CONTENT_MODIFIED, "document changed", |_, target| {
            target == uri
        })?;
        if self.jobs.worker.is_none() {
            return Ok(());
        }
        let epoch = self.jobs.changed();
        if self.documents.contains_key(uri) {
            self.jobs.epochs.insert(uri.to_owned(), epoch);
        } else {
            self.jobs.epochs.remove(uri);
        }
        if self.jobs.active.as_ref().is_some_and(|a| a.uri == uri) {
            self.jobs.cancel_active();
        }
        self.reject_waiting(CONTENT_MODIFIED, "document changed", |w| {
            w.target.as_deref().is_none_or(|target| target == uri)
        })
    }
    pub(super) fn changed_languages(&mut self, changed: bool) -> io::Result<()> {
        if !changed {
            return Ok(());
        }
        self.reload = true;
        self.navigation_grammars.clear();
        self.cancel_projections(CONTENT_MODIFIED, "workspace changed", |_, _| true)?;
        if self.jobs.worker.is_some() {
            self.jobs.workspace = self.jobs.changed();
            if let Some(active) = self
                .jobs
                .active
                .as_ref()
                .filter(|a| !a.cancelled.load(Ordering::Relaxed))
            {
                if active.disk {
                    self.disk_pending.insert(active.uri.clone());
                } else {
                    self.pending.insert(active.uri.clone());
                }
            }
            self.jobs.cancel_active();
            self.reject_waiting(CONTENT_MODIFIED, "workspace changed", |_| true)?;
        }
        Ok(())
    }
    fn reject_waiting(
        &mut self,
        code: i64,
        reason: &str,
        reject: impl Fn(&Waiting) -> bool,
    ) -> io::Result<()> {
        let mut keep = Vec::new();
        for waiting in std::mem::take(&mut self.jobs.waiting) {
            if reject(&waiting) {
                self.error(waiting.message["id"].clone(), code, reason)?;
            } else {
                keep.push(waiting);
            }
        }
        self.jobs.waiting = keep;
        Ok(())
    }
    pub(super) fn cancel_request(&mut self, id: &Value) -> io::Result<()> {
        if !id.is_number() && !id.is_string() {
            return Ok(());
        }
        self.cancel_projections(REQUEST_CANCELLED, "request cancelled", |request, _| {
            request == id
        })?;
        self.reject_waiting(REQUEST_CANCELLED, "request cancelled", |w| {
            w.message["id"] == *id
        })
    }
    fn unsettled(&self, target: Option<&str>) -> bool {
        self.reload
            || match target {
                Some(uri) => {
                    self.pending.contains(uri)
                        || self.jobs.active.as_ref().is_some_and(|a| a.uri == uri)
                }
                None => {
                    !self.pending.is_empty() || self.jobs.active.as_ref().is_some_and(|a| !a.disk)
                }
            }
    }
    pub(super) fn defer_request(&mut self, message: &Value) -> io::Result<bool> {
        if self.jobs.worker.is_none() {
            return Ok(false);
        }
        let method = message["method"].as_str().unwrap_or_default();
        let target = if method == "workspace/symbol" {
            None
        } else if document_method(method) {
            let uri = message["params"]["textDocument"]["uri"]
                .as_str()
                .unwrap_or_default();
            if !self.documents.contains_key(uri) {
                return Ok(false);
            }
            Some(uri.to_owned())
        } else {
            return Ok(false);
        };
        if !self.unsettled(target.as_deref()) {
            return Ok(false);
        }
        if self.jobs.waiting.len() >= MAX_WAITING {
            self.error(
                message["id"].clone(),
                SERVER_CANCELLED,
                "too many requests awaiting analysis",
            )?;
            return Ok(true);
        }
        let stamp = target.as_deref().and_then(|uri| self.stamp(uri));
        self.jobs.waiting.push(Waiting {
            message: message.clone(),
            target: target.clone(),
            stamp,
            revision: self.jobs.revision,
        });
        self.expedite(target.as_deref())?;
        Ok(true)
    }
    fn answer_settled(&mut self) -> io::Result<()> {
        for waiting in std::mem::take(&mut self.jobs.waiting) {
            let stale = match waiting.target.as_deref() {
                Some(uri) => self.stamp(uri) != waiting.stamp,
                None => self.jobs.revision != waiting.revision,
            };
            if stale {
                self.error(
                    waiting.message["id"].clone(),
                    CONTENT_MODIFIED,
                    "analysis input changed",
                )?;
            } else if self.unsettled(waiting.target.as_deref()) {
                self.jobs.waiting.push(waiting);
            } else {
                let id = waiting.message["id"].clone();
                let method = waiting.message["method"].as_str().unwrap_or_default();
                let params = waiting
                    .message
                    .get("params")
                    .cloned()
                    .unwrap_or(Value::Null);
                match self.request(method, &params) {
                    Ok(result) => self.send(json!({"jsonrpc":"2.0","id":id,"result":result}))?,
                    Err((code, message)) => self.error(id, code, &message)?,
                }
            }
        }
        Ok(())
    }
    pub(super) fn pump(&mut self) -> io::Result<()> {
        if self.jobs.worker.is_none() {
            return Ok(());
        }
        self.answer_settled()?;
        while self.jobs.active.is_none() {
            let next = if let Some(uri) = self.timing.pop(&self.pending) {
                self.pending.remove(&uri);
                Some((uri, false))
            } else if !self.reload {
                self.disk_pending.pop_first().map(|uri| (uri, true))
            } else {
                None
            };
            let Some((uri, disk)) = next else {
                break;
            };
            let path = if disk {
                let path = self.disk_source(&uri);
                if path.is_none() {
                    self.commit_disk_diagnostics(&uri, None)?;
                }
                path
            } else {
                uri::to_path(&uri)
            };
            if let Some(path) = path {
                let stamp = if disk {
                    Stamp {
                        document: 0,
                        workspace: self.jobs.workspace,
                    }
                } else if let Some(stamp) = self.stamp(&uri) {
                    stamp
                } else {
                    continue;
                };
                self.jobs.ticket = self
                    .jobs
                    .ticket
                    .checked_add(1)
                    .expect("analysis ticket capacity");
                let ticket = self.jobs.ticket;
                let cancelled = Arc::new(AtomicBool::new(false));
                let job = Job {
                    ticket,
                    uri: uri.clone(),
                    stamp,
                    path,
                    text: self
                        .documents
                        .get(&uri)
                        .map(|document| document.text.clone()),
                    registry: self.registry.clone(),
                    buffers: if disk {
                        HashMap::new()
                    } else {
                        self.buffers().0
                    },
                    previous: self.analyses.get(&uri).cloned(),
                    cancelled: cancelled.clone(),
                };
                self.jobs.active = Some(Active {
                    ticket,
                    uri,
                    stamp,
                    cancelled,
                    disk,
                });
                if !self.jobs.worker.as_ref().unwrap().submit(job) {
                    return Err(io::Error::other("analysis worker unavailable"));
                }
            }
        }
        // Skipped URIs have no completion wake. Settle their requests now,
        // including a workspace barrier when the entire batch was unsupported.
        self.answer_settled()?;
        if self.jobs.shutdown_id.is_some()
            && !self.reload
            && self.pending.is_empty()
            && self.disk_pending.is_empty()
            && self.jobs.active.is_none()
            && self.jobs.waiting.is_empty()
            && self
                .projections
                .as_ref()
                .is_none_or(syntax_projection::State::is_idle)
        {
            let id = self.jobs.shutdown_id.take().unwrap();
            self.send(json!({"jsonrpc":"2.0","id":id,"result":null}))?;
            self.jobs.exit_ready = self.jobs.exit_after_shutdown;
        }
        Ok(())
    }
    pub(super) fn completed(&mut self, done: Completion) -> io::Result<()> {
        if !self
            .jobs
            .active
            .as_ref()
            .is_some_and(|a| a.ticket == done.ticket && a.uri == done.uri && a.stamp == done.stamp)
        {
            return Ok(());
        }
        let active = self.jobs.active.take().unwrap();
        if active.cancelled.load(Ordering::Relaxed) {
            return Ok(());
        }
        if active.disk {
            return match done.outcome {
                Outcome::Analyzed(result) => {
                    self.commit_disk_diagnostics(&done.uri, result.as_deref())
                }
                Outcome::Failed | Outcome::Cancelled => Ok(()),
            };
        }
        if self.stamp(&done.uri) != Some(done.stamp) {
            return Ok(());
        }
        if let Outcome::Analyzed(Some(result)) = &done.outcome {
            let buffers = self.buffers();
            if result
                .group
                .as_ref()
                .is_some_and(|group| !group.current(&|p| buffers.get(p)))
            {
                self.pending.insert(done.uri.clone());
                self.schedule_document(&done.uri);
                self.expedite(Some(&done.uri))?;
                return Ok(());
            }
        }
        match done.outcome {
            Outcome::Analyzed(result) => {
                self.commit_analysis(&done.uri, result.map(|analysis| *analysis))
            }
            Outcome::Cancelled => Ok(()),
            Outcome::Failed => {
                self.analyses.remove(&done.uri);
                self.reject_waiting(INTERNAL_ERROR, "background analysis failed", |w| {
                    w.target.as_deref().is_none_or(|uri| uri == done.uri)
                })?;
                self.publish(
                    &done.uri,
                    vec![diagnostic(
                        &LineIndex::new(""),
                        [0, 0],
                        1,
                        "background analysis failed",
                    )],
                )
            }
        }
    }
    pub(super) fn begin_shutdown(&mut self, id: Value) -> io::Result<()> {
        self.shutdown = true;
        self.disk_pending.clear();
        if self.jobs.active.as_ref().is_some_and(|a| a.disk) {
            self.jobs.cancel_active();
        }
        self.jobs.shutdown_id = Some(id);
        self.flush()
    }
    /// Once shutdown is accepted, preserve its drain barrier even for a
    /// pipelined exit/EOF. A bare exit/EOF still terminates immediately.
    pub(super) fn terminate(&mut self) -> bool {
        if self.jobs.shutdown_id.is_some() {
            self.jobs.exit_after_shutdown = true;
            false
        } else {
            true
        }
    }
}
fn document_method(method: &str) -> bool {
    matches!(
        method,
        "textDocument/semanticTokens/full"
            | "textDocument/documentSymbol"
            | "textDocument/foldingRange"
            | "textDocument/selectionRange"
            | "textDocument/definition"
            | "textDocument/declaration"
            | "textDocument/hover"
            | "textDocument/references"
            | "textDocument/documentHighlight"
            | "textDocument/prepareRename"
            | "textDocument/rename"
            | "textDocument/completion"
            | "textDocument/signatureHelp"
            | "textDocument/formatting"
            | "textDocument/rangeFormatting"
            | "textDocument/onTypeFormatting"
            | "textDocument/codeAction"
            | "textDocument/inlayHint"
    )
}
