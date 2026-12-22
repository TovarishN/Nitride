//! Bounded request work for host-language syntax projections.
use super::*;
use crate::{analysis::Analysis, registry::Loaded};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_REQUESTS: usize = 16;
const MAX_PENDING_BYTES: usize = 32 * 1024 * 1024;
type Reply = Result<Value, (i64, String)>;

struct Request {
    id: Value,
    uri: String,
    text: String,
    language: Arc<Loaded>,
    previous: Option<Arc<Analysis>>,
}

struct Active {
    id: Option<Value>,
    uri: String,
    bytes: usize,
    cancelled: Arc<AtomicBool>,
}

pub(super) struct State {
    sender: mpsc::SyncSender<(Request, Arc<AtomicBool>)>,
    queued: VecDeque<Request>,
    active: Option<Active>,
    bytes: usize,
}

impl State {
    pub(super) fn spawn(done: impl Fn(Reply) + Send + 'static) -> Self {
        let (sender, receiver) = mpsc::sync_channel::<(Request, Arc<AtomicBool>)>(1);
        std::thread::spawn(move || {
            while let Ok((request, flag)) = receiver.recv() {
                let token = nitride_core::CancellationToken::from_flag(flag);
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    nitride_core::with_cancellation(&token, || {
                        project(
                            &request.language,
                            &request.text,
                            request.previous.as_deref(),
                        )
                    })
                }))
                .unwrap_or_else(|_| Err((-32603, "background syntax projection failed".into())));
                done(result);
            }
        });
        Self {
            sender,
            queued: VecDeque::new(),
            active: None,
            bytes: 0,
        }
    }

    pub(super) fn is_idle(&self) -> bool {
        self.active.is_none() && self.queued.is_empty()
    }

    fn pump(&mut self) -> io::Result<()> {
        if self.active.is_none()
            && let Some(request) = self.queued.pop_front()
        {
            let cancelled = Arc::new(AtomicBool::new(false));
            self.active = Some(Active {
                id: Some(request.id.clone()),
                uri: request.uri.clone(),
                bytes: request.text.len(),
                cancelled: cancelled.clone(),
            });
            self.sender
                .try_send((request, cancelled))
                .map_err(|_| io::Error::other("syntax projection worker unavailable"))?;
        }
        Ok(())
    }

    fn cancel(&mut self, matches: impl Fn(&Value, &str) -> bool) -> Vec<Value> {
        let mut ids = Vec::new();
        if let Some(active) = &mut self.active
            && let Some(id) = &active.id
            && matches(id, &active.uri)
        {
            active.cancelled.store(true, Ordering::Relaxed);
            ids.extend(active.id.take());
        }
        self.queued.retain(|request| {
            if matches(&request.id, &request.uri) {
                self.bytes -= request.text.len();
                ids.push(request.id.clone());
                false
            } else {
                true
            }
        });
        ids
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(active) = &self.active {
            active.cancelled.store(true, Ordering::Relaxed);
        }
    }
}

impl<W: Write> Server<W> {
    pub(super) fn queue_projection(&mut self, id: Value, params: &Value) -> io::Result<()> {
        let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
        let (path, text) = match input(uri, params) {
            Ok(values) => values,
            Err((code, message)) => return self.error(id, code, &message),
        };
        if std::mem::take(&mut self.reload) {
            self.timing.loaded();
            self.reload_languages()?;
        }
        let Some(language) = language(&self.registry, &path) else {
            return self.send(json!({"jsonrpc":"2.0","id":id,"result":{"nodes":[]}}));
        };
        let state = self
            .projections
            .as_mut()
            .expect("background projection worker");
        if state.queued.len() + usize::from(state.active.is_some()) >= MAX_REQUESTS
            || text.len() > MAX_PENDING_BYTES.saturating_sub(state.bytes)
        {
            return self.error(id, -32802, "syntax projection queue limit exceeded");
        }
        state.bytes += text.len();
        state.queued.push_back(Request {
            id,
            uri: uri.to_owned(),
            text: text.to_owned(),
            language,
            previous: self.analyses.get(uri).cloned(),
        });
        state.pump()
    }

    pub(super) fn projection_completed(&mut self, result: Reply) -> io::Result<()> {
        let state = self
            .projections
            .as_mut()
            .expect("background projection worker");
        let active = state.active.take().expect("active projection request");
        state.bytes -= active.bytes;
        state.pump()?;
        if let Some(id) = active.id {
            match result {
                Ok(result) => self.send(json!({"jsonrpc":"2.0","id":id,"result":result})),
                Err((code, message)) => self.error(id, code, &message),
            }
        } else {
            Ok(())
        }
    }

    pub(super) fn cancel_projections(
        &mut self,
        code: i64,
        reason: &str,
        matches: impl Fn(&Value, &str) -> bool,
    ) -> io::Result<()> {
        if let Some(state) = &mut self.projections {
            for id in state.cancel(matches) {
                self.error(id, code, reason)?;
            }
        }
        Ok(())
    }
}

pub(super) fn input<'a>(uri: &str, params: &'a Value) -> Result<(PathBuf, &'a str), (i64, String)> {
    let path = uri::to_path(uri).ok_or_else(|| (INVALID_PARAMS, "expected a file URI".into()))?;
    let text = params["text"]
        .as_str()
        .ok_or_else(|| (INVALID_PARAMS, "expected text".into()))?;
    Ok((path, text))
}

pub(super) fn language(registry: &Registry, path: &Path) -> Option<Arc<Loaded>> {
    registry
        .for_path(path)?
        .current
        .clone()
        .filter(|loaded| nitride_prepare::projection::has_rewrites(&loaded.prepared.data))
}

pub(super) fn project(loaded: &Loaded, text: &str, previous: Option<&Analysis>) -> Reply {
    let language = loaded.language.language();
    let edits = |tree: &nitride_core::SyntaxTree<'_>| {
        nitride_prepare::projection::source_edits(&loaded.prepared.data, language, tree)
            .map(|nodes| json!({"nodes":nodes}))
            .map_err(|error| (INVALID_REQUEST, error.into()))
    };
    if let Some(snapshot) = previous
        .filter(|analysis| analysis.lines.text() == text)
        .and_then(|analysis| analysis.snapshot.as_ref())
        && snapshot.same_language(&loaded.language)
        && let Ok(Some(result)) =
            snapshot.with_tree(|tree| (tree.source == text).then(|| edits(tree)))
    {
        return result;
    }
    if nitride_core::cancellation_requested() {
        return Err((-32800, "syntax projection cancelled".into()));
    }
    let parsed =
        nitride_core::parse_recovering(language, text, Default::default(), Default::default());
    edits(&parsed.tree)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn cancellation_answers_once_and_discards_late_projection_result() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let (sender, _receiver) = mpsc::sync_channel(1);
        let mut server = Server::new(Vec::new(), &ServeOptions::default());
        server.projections = Some(State {
            sender,
            queued: VecDeque::new(),
            active: Some(Active {
                id: Some(json!(7)),
                uri: "file:///source.projected".into(),
                bytes: 3,
                cancelled: cancelled.clone(),
            }),
            bytes: 3,
        });
        server.cancel_request(&json!(7)).unwrap();
        assert!(cancelled.load(Ordering::Relaxed));
        server
            .projection_completed(Ok(json!({"nodes":[]})))
            .unwrap();
        let state = server.projections.as_ref().unwrap();
        assert_eq!(state.bytes, 0);
        assert!(state.is_idle());
        let mut output = Cursor::new(server.output.as_slice());
        let reply = rpc::read(&mut output).unwrap().unwrap().unwrap();
        assert_eq!(reply["id"], 7);
        assert_eq!(reply["error"]["code"], -32800);
        assert!(rpc::read(&mut output).unwrap().is_none());
    }
}
