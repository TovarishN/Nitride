//! The message loop: document sync, debounced analysis and request dispatch.
use crate::analysis::{self, Analysis};
use crate::background;
mod jobs;
mod schedule;
mod syntax_projection;
mod workspace_diagnostics;
use crate::grammar_index::{self, GrammarIndex};
use crate::lines::LineIndex;
use crate::navigation::{self, GrammarAt};
use crate::registry::Registry;
use crate::{Builtins, ServeOptions, rpc, structure, tokens, uri};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;

enum Incoming {
    Message(Value),
    Malformed(String),
    Wake,
    Projection(Result<Value, (i64, String)>),
    End,
}

use crate::document::Document;

type IndexedGrammar = (Arc<GrammarIndex>, usize);

pub struct Server<W: Write> {
    output: W,
    shutdown: bool,
    pub documents: HashMap<String, Document>,
    /// Path-based language-input classification, refreshed on open/reload.
    input_documents: std::collections::HashSet<String>,
    /// Documents whose analysis is out of date.
    pending: BTreeSet<String>,
    disk_pending: BTreeSet<String>,
    disk_published: BTreeSet<String>,
    program_config_published: Option<String>,
    program_config_snapshot: Option<(PathBuf, Option<String>)>,
    workspace_folders_changed: bool,
    debounce: Duration,
    timing: schedule::Schedule,
    folders: Vec<PathBuf>,
    pub registry: Registry,
    builtins: Option<&'static Builtins>,
    /// A warning to show once the client is initialized.
    notice: Option<String>,
    /// Manifests, grammars or catalogs changed since languages were loaded.
    reload: bool,
    pub analyses: HashMap<String, Arc<Analysis>>,
    /// Every workspace grammar, indexed on demand and dropped when languages
    /// or grammar buffers change.
    grammars: Option<GrammarIndex>,
    /// Parsed grammar sets reused by hover and navigation until inputs change.
    navigation_grammars: HashMap<String, IndexedGrammar>,
    definition_links: bool,
    declaration_links: bool,
    /// The client colours palette token types (`initializationOptions.paletteTokens`).
    palette: bool,
    library_documents: bool,
    project_create: bool,
    action_resolve: bool,
    jobs: jobs::State,
    projections: Option<syntax_projection::State>,
}

pub fn run(
    input: impl BufRead + Send + 'static,
    output: impl Write,
    options: ServeOptions,
    value_evaluator: Option<crate::ValueEvaluator>,
) -> io::Result<()> {
    run_with_analyzer(
        input,
        output,
        options,
        value_evaluator,
        Box::new(background::Job::analyze),
    )
}

fn run_with_analyzer(
    input: impl BufRead + Send + 'static,
    output: impl Write,
    options: ServeOptions,
    value_evaluator: Option<crate::ValueEvaluator>,
    analyze: background::Analyzer,
) -> io::Result<()> {
    let (sender, receiver) = mpsc::channel();
    let (completed_sender, completed_receiver) = mpsc::sync_channel::<background::Completion>(1);
    let input_sender = sender.clone();
    std::thread::spawn(move || {
        let mut input = input;
        while let Ok(Some(message)) = rpc::read(&mut input) {
            let incoming = match message {
                Ok(value) => Incoming::Message(value),
                Err(error) => Incoming::Malformed(error),
            };
            if input_sender.send(incoming).is_err() {
                break;
            }
        }
        let _ = input_sender.send(Incoming::End);
    });
    let mut server = Server::new(output, &options);
    server.registry.value_evaluator = value_evaluator;
    if !options.debounce.is_zero() {
        let projection_sender = sender.clone();
        server.projections = Some(syntax_projection::State::spawn(move |result| {
            let _ = projection_sender.send(Incoming::Projection(result));
        }));
        server.jobs.worker = Some(background::Worker::spawn(
            move |done| {
                let _ = completed_sender.send(done);
                let _ = sender.send(Incoming::Wake);
            },
            analyze,
        ));
    }
    loop {
        // One completion and one input per turn: neither a queued client stream
        // nor a ready batch of small documents can starve the other.
        if let Ok(done) = completed_receiver.try_recv() {
            server.completed(done)?;
            server.pump()?;
            if server.jobs.exit_ready {
                return Ok(());
            }
        }
        server.timing.retain(&server.pending, server.reload);
        let deadline = server
            .timing
            .next(server.reload)
            .filter(|_| !options.debounce.is_zero());
        let incoming = if let Some(deadline) = deadline {
            match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(incoming) => incoming,
                Err(RecvTimeoutError::Timeout) => {
                    server.flush_due()?;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        } else {
            match receiver.recv() {
                Ok(incoming) => incoming,
                Err(_) => return Ok(()),
            }
        };
        match incoming {
            Incoming::Message(message) => {
                if server.handle(message)? {
                    return Ok(());
                }
            }
            Incoming::Malformed(error) => server.error(Value::Null, PARSE_ERROR, &error)?,
            Incoming::Wake => {}
            Incoming::Projection(result) => server.projection_completed(result)?,
            Incoming::End => {
                if server.terminate() {
                    return Ok(());
                }
            }
        }
        // Give the next queued edit/close/exit a chance to supersede old work,
        // then enforce expiry even if unrelated input keeps the queue occupied.
        if options.debounce.is_zero() {
            server.flush()?;
        } else if server
            .timing
            .next(server.reload)
            .is_some_and(|due| Instant::now() >= due)
        {
            server.flush_due()?;
        }
        server.pump()?;
        if server.jobs.exit_ready {
            return Ok(());
        }
    }
}

impl<W: Write> Drop for Server<W> {
    fn drop(&mut self) {
        self.jobs.cancel_active();
    }
}

impl<W: Write> Server<W> {
    fn new(output: W, options: &ServeOptions) -> Self {
        Self {
            output,
            shutdown: false,
            documents: HashMap::new(),
            input_documents: Default::default(),
            pending: BTreeSet::new(),
            disk_pending: BTreeSet::new(),
            disk_published: BTreeSet::new(),
            program_config_published: None,
            program_config_snapshot: None,
            workspace_folders_changed: false,
            debounce: options.debounce,
            timing: schedule::Schedule::default(),
            folders: Vec::new(),
            registry: Registry::new(options.natives, options.builtins, None),
            builtins: options.builtins,
            notice: None,
            reload: false,
            analyses: HashMap::new(),
            grammars: None,
            navigation_grammars: HashMap::new(),
            definition_links: false,
            declaration_links: false,
            palette: false,
            library_documents: false,
            project_create: false,
            action_resolve: false,
            jobs: jobs::State::default(),
            projections: None,
        }
    }

    fn send(&mut self, message: Value) -> io::Result<()> {
        rpc::write(&mut self.output, &message)
    }

    fn error(&mut self, id: Value, code: i64, message: &str) -> io::Result<()> {
        self.send(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}))
    }

    /// Handles one message; true after `exit`.
    fn handle(&mut self, message: Value) -> io::Result<bool> {
        let Some(method) = message["method"].as_str().map(str::to_owned) else {
            return Ok(false); // A response to a request of ours.
        };
        let Some(id) = message.get("id").cloned() else {
            let params = message.get("params").cloned().unwrap_or(Value::Null);
            return self.notification(&method, params);
        };
        let params = message.get("params").unwrap_or(&Value::Null);
        if self.shutdown {
            return self
                .error(id, INVALID_REQUEST, "server is shutting down")
                .map(|_| false);
        }
        if self.jobs.worker.is_some() && method == "shutdown" {
            self.begin_shutdown(id)?;
            return Ok(false);
        }
        if method == "nitride/syntaxTokens" && self.projections.is_some() {
            self.queue_projection(id, params)?;
            return Ok(false);
        }
        if let Some(uri) = params["textDocument"]["uri"].as_str() {
            self.refresh_closed_program_config()?;
            if let Some(group) = self.analyses.get(uri).and_then(|a| a.group.as_ref()) {
                let buffers = self.buffers();
                if !group.current(&|p| buffers.get(p)) && !self.pending.contains(uri) {
                    self.changed_program(uri)?;
                    self.pending.insert(uri.to_owned());
                    self.changed_document(uri)?;
                    self.schedule_document(uri);
                }
            }
        }
        if self.defer_request(&message)? {
            return Ok(false);
        }
        let result = match method.as_str() {
            "initialize" => Ok(self.initialize(params)),
            "shutdown" => {
                self.flush()?;
                self.shutdown = true;
                Ok(Value::Null)
            }
            _ => self.request(&method, params),
        };
        match result {
            Ok(result) => {
                self.send(json!({"jsonrpc":"2.0","id":id,"result":result}))?;
                if let Some(notice) = self.notice.take() {
                    self.send(json!({"jsonrpc":"2.0","method":"window/showMessage",
                        "params":{"type":2,"message":notice}}))?;
                }
            }
            Err((code, message)) => self.error(id, code, &message)?,
        }
        Ok(false)
    }

    fn initialize(&mut self, params: &Value) -> Value {
        let folders = params["workspaceFolders"]
            .as_array()
            .map(|folders| folders.iter().filter_map(|f| f["uri"].as_str()).collect())
            .unwrap_or_else(|| params["rootUri"].as_str().into_iter().collect::<Vec<_>>());
        self.folders = folders.into_iter().filter_map(uri::to_path).collect();
        self.reload = true;
        if let Some(builtins) = self.builtins
            && let option = &params["initializationOptions"]["languageVersion"]
            && !option.is_null()
        {
            // Settings files also say 14 and 7.3, without quotes.
            let version = match option.as_str() {
                Some(name) => builtins.version(name),
                None => builtins.version(&option.to_string()),
            };
            self.notice = version.as_ref().err().cloned();
            let value_evaluator = self.registry.value_evaluator;
            self.registry = Registry::new(*self.registry.natives(), self.builtins, version.ok());
            self.registry.value_evaluator = value_evaluator;
        }
        self.registry.workspace_manifest = params["initializationOptions"]["workspaceManifestUri"]
            .as_str()
            .and_then(uri::to_path);
        self.project_create = params["capabilities"]["workspace"]["workspaceEdit"]["documentChanges"]
            == true
            && params["capabilities"]["workspace"]["workspaceEdit"]["resourceOperations"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == "create"));
        self.action_resolve =
            params["capabilities"]["textDocument"]["codeAction"]["resolveSupport"]["properties"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == "edit"));
        self.library_documents =
            params["initializationOptions"]["libraryDocuments"].as_bool() == Some(true);
        self.palette = params["initializationOptions"]["paletteTokens"].as_bool() == Some(true);
        self.definition_links = params["capabilities"]["textDocument"]["definition"]["linkSupport"]
            .as_bool()
            == Some(true);
        self.declaration_links =
            params["capabilities"]["textDocument"]["declaration"]["linkSupport"].as_bool()
                == Some(true);
        let mut result = json!({
            "capabilities": {
                "positionEncoding": "utf-16",
                "executeCommandProvider":{"commands":["nitride.createLanguage"]},
                "textDocumentSync": 2,
                "workspace": {"workspaceFolders": {"supported": true, "changeNotifications": true}},
                "semanticTokensProvider": {
                    "legend": {"tokenTypes": tokens::legend(self.palette), "tokenModifiers": tokens::MODIFIERS},
                    "full": true,
                },
                "documentSymbolProvider": true,
                "foldingRangeProvider": true,
                "selectionRangeProvider": true,
                "hoverProvider": true,
                "definitionProvider": true,
                "declarationProvider": true,
                "referencesProvider": true,
                "documentHighlightProvider": true,
                "renameProvider": {"prepareProvider": true},
                "workspaceSymbolProvider": true,
                "inlayHintProvider": true,
                "codeActionProvider": {"codeActionKinds": ["quickfix", "source.fixAll"], "resolveProvider":true},
                "completionProvider": {"triggerCharacters": ["."]},
                "signatureHelpProvider": {"triggerCharacters": ["(", ","]},
                "documentFormattingProvider": true,
                "documentRangeFormattingProvider": true,
                "documentOnTypeFormattingProvider": {"firstTriggerCharacter": "}"},
            },
            "serverInfo": {"name": "nitride", "version": env!("CARGO_PKG_VERSION")},
        });
        // A client whose languages have a formatter elsewhere, or none.
        if params["initializationOptions"]["formatting"].as_bool() == Some(false) {
            let capabilities = result["capabilities"].as_object_mut().unwrap();
            capabilities.retain(|key, _| !key.ends_with("FormattingProvider"));
        }
        result
    }

    fn request(&mut self, method: &str, params: &Value) -> Result<Value, (i64, String)> {
        let uri = params["textDocument"]["uri"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if uri.starts_with("nitride-lib:")
            && matches!(
                method,
                "textDocument/rename"
                    | "textDocument/prepareRename"
                    | "textDocument/formatting"
                    | "textDocument/rangeFormatting"
                    | "textDocument/onTypeFormatting"
                    | "textDocument/codeAction"
            )
        {
            return if method.contains("Rename") || method.ends_with("/rename") {
                Err((
                    INVALID_PARAMS,
                    "bundled library sources are read-only".into(),
                ))
            } else {
                Ok(json!([]))
            };
        }
        if matches!(
            method,
            "textDocument/hover"
                | "textDocument/definition"
                | "textDocument/declaration"
                | "textDocument/completion"
                | "textDocument/references"
                | "textDocument/documentHighlight"
                | "textDocument/inlayHint"
                | "textDocument/prepareRename"
                | "textDocument/rename"
        ) {
            let uri_of = self.uri_of();
            let links = if method == "textDocument/declaration" {
                self.declaration_links
            } else {
                self.definition_links
            };
            if let Some(analysis) = self.current(&uri) {
                if let Some(group) = &analysis.group {
                    if let Some(result) =
                        group.request(analysis, method, params, uri_of.as_ref(), links)
                    {
                        return Ok(result);
                    }
                }
            }
        }
        match method {
            "nitride/syntaxTokens" => self.syntax_tokens(&uri, params),
            "codeAction/resolve" => {
                if std::mem::take(&mut self.reload) {
                    self.reload_languages()
                        .map_err(|e| (INVALID_REQUEST, e.to_string()))?;
                }
                Ok(self.project_action_context().resolve_action(params))
            }
            "workspace/executeCommand" => {
                if params["command"] != "nitride.createLanguage" {
                    return Err((INVALID_PARAMS, "unknown command".into()));
                }
                let options = &params["arguments"][0];
                let field = |key| {
                    options[key]
                        .as_str()
                        .ok_or_else(|| (INVALID_PARAMS, format!("missing {key}")))
                };
                let directory = uri::to_path(field("directory")?)
                    .ok_or_else(|| (INVALID_PARAMS, "target requires file URI".into()))?;
                let directory =
                    nitride_prepare::authoring::workspace_target(&directory, &self.folders)
                        .map_err(|e| (INVALID_PARAMS, e.to_string()))?;
                let kind = match options["kind"].as_str().unwrap_or("typed") {
                    "typed" => nitride_prepare::authoring::TemplateKind::Typed,
                    "syntax" => nitride_prepare::authoring::TemplateKind::Syntax,
                    _ => return Err((INVALID_PARAMS, "unknown template kind".into())),
                };
                let plan = nitride_prepare::authoring::plan_language(
                    &nitride_prepare::authoring::TemplateOptions {
                        name: field("name")?.into(),
                        extension: field("extension")?.into(),
                        kind,
                    },
                )
                .map_err(|e| (INVALID_PARAMS, e.to_string()))?;
                if plan.files.iter().any(|file| {
                    self.documents
                        .keys()
                        .filter_map(|u| uri::to_path(u))
                        .any(|p| {
                            crate::registry::same_file(&p, &directory.join(&file.relative_path))
                        })
                }) {
                    return Err((
                        INVALID_PARAMS,
                        "a planned target is already open in the editor".into(),
                    ));
                }
                let report = nitride_prepare::authoring::create_language(&directory, &plan)
                    .map_err(|e| (INVALID_PARAMS, e.to_string()))?;
                Ok(
                    json!({"directory":uri::from_path(&directory),"created":report.created.iter().map(|p|uri::from_path(p)).collect::<Vec<_>>()}),
                )
            }
            "nitride/librarySource" => {
                let source = params["uri"]
                    .as_str()
                    .and_then(nitride_prepare::stdlib::source)
                    .ok_or_else(|| (INVALID_PARAMS, "unknown canonical library URI".into()))?;
                Ok(json!(source.text))
            }
            "textDocument/semanticTokens/full" => {
                let palette = self.palette;
                let data = self
                    .current(&uri)
                    .map(|a| tokens::encode(a, palette))
                    .unwrap_or_default();
                Ok(json!({ "data": data }))
            }
            "textDocument/documentSymbol" => {
                Ok(self.current(&uri).map_or(json!([]), structure::symbols))
            }
            "textDocument/foldingRange" => {
                Ok(self.current(&uri).map_or(json!([]), structure::folds))
            }
            "textDocument/selectionRange" => {
                let positions = params["positions"].as_array().cloned().unwrap_or_default();
                Ok(self
                    .current(&uri)
                    .map_or(json!([]), |a| structure::selections(a, &positions)))
            }
            "textDocument/hover" | "textDocument/completion" if uri.ends_with(".nproj") => {
                let Some(path) = uri::to_path(&uri) else {
                    return Ok(Value::Null);
                };
                let Some(analysis) = self.current(&uri) else {
                    return Ok(Value::Null);
                };
                let offset = analysis.lines.offset(
                    params["position"]["line"].as_u64().unwrap_or(0) as u32,
                    params["position"]["character"].as_u64().unwrap_or(0) as u32,
                );
                if method.ends_with("hover") {
                    Ok(crate::project_assist::hover(&path, &analysis.lines, offset))
                } else {
                    Ok(crate::project_assist::completions(
                        &path,
                        &analysis.lines,
                        offset,
                    ))
                }
            }
            "textDocument/definition" | "textDocument/declaration" if uri.ends_with(".nproj") => {
                let links = if method == "textDocument/definition" {
                    self.definition_links
                } else {
                    self.declaration_links
                };
                Ok(self
                    .project_definition(&uri, params, links)
                    .unwrap_or(Value::Null))
            }
            "textDocument/hover"
            | "textDocument/definition"
            | "textDocument/declaration"
            | "textDocument/references"
            | "textDocument/documentHighlight"
            | "textDocument/prepareRename"
            | "textDocument/rename" => {
                let Some((offset, grammar)) = self.located(&uri, params) else {
                    return Ok(match method {
                        "textDocument/references" | "textDocument/documentHighlight" => json!([]),
                        _ => Value::Null,
                    });
                };
                let analysis = &self.analyses[&uri];
                let at = grammar
                    .as_ref()
                    .map(|(index, file)| GrammarAt { index, file: *file });
                Ok(match method {
                    "textDocument/hover" => navigation::hover(analysis, offset, at),
                    "textDocument/references" => {
                        let include = params["context"]["includeDeclaration"]
                            .as_bool()
                            .unwrap_or(false);
                        let mut locations =
                            navigation::references(analysis, &uri, offset, at, include);
                        if !self.library_documents {
                            if let Some(items) = locations.as_array_mut() {
                                items.retain(|l| {
                                    !l["uri"]
                                        .as_str()
                                        .is_some_and(|u| u.starts_with("nitride-lib:"))
                                });
                            }
                        }
                        locations
                    }
                    "textDocument/documentHighlight" => {
                        navigation::highlights(analysis, &uri, offset, at)
                    }
                    "textDocument/prepareRename" => {
                        navigation::prepare_rename(analysis, offset, at)?
                    }
                    "textDocument/rename" => {
                        let name = params["newName"].as_str().unwrap_or_default();
                        navigation::rename(analysis, &uri, offset, at, name)?
                    }
                    _ => {
                        let links = if method == "textDocument/definition" {
                            self.definition_links
                        } else {
                            self.declaration_links
                        };
                        if at.is_none()
                            && let Some((origin, locations)) = self.catalog_definition(&uri, offset)
                        {
                            let analysis = &self.analyses[&uri];
                            return Ok(navigation::definition_locations(
                                analysis, origin, locations, links,
                            ));
                        }
                        let location = navigation::definition(analysis, &uri, offset, at);
                        if location.is_null()
                            && at.is_none()
                            && let Some((origin, target)) = self.syntax_definition(&uri, offset)
                        {
                            return Ok(navigation::definition_locations(
                                analysis,
                                origin,
                                vec![target],
                                links,
                            ));
                        }
                        if !self.library_documents
                            && location["uri"]
                                .as_str()
                                .is_some_and(|u| u.starts_with("nitride-lib:"))
                        {
                            Value::Null
                        } else if links {
                            navigation::definition_link(analysis, offset, at, location)
                        } else {
                            location
                        }
                    }
                })
            }
            "textDocument/completion" => {
                let Some((offset, grammar)) = self.located(&uri, params) else {
                    return Ok(json!([]));
                };
                let analysis = &self.analyses[&uri];
                let at = grammar
                    .as_ref()
                    .map(|(index, file)| GrammarAt { index, file: *file });
                Ok(crate::completion::items(analysis, offset, at))
            }
            "textDocument/signatureHelp" => {
                let Some((offset, _)) = self.located(&uri, params) else {
                    return Ok(Value::Null);
                };
                let analysis = &self.analyses[&uri];
                let Some(tree) = &analysis.tree else {
                    return Ok(Value::Null);
                };
                let mut leaves: Vec<[u32; 2]> = tree
                    .nodes
                    .iter()
                    .filter(|n| n.child_count == 0 && n.span[0] < n.span[1])
                    .map(|n| n.span)
                    .collect();
                leaves.sort_unstable();
                Ok(crate::signatures::help(
                    analysis.lines.text(),
                    offset,
                    tree.grammar.language(),
                    &leaves,
                ))
            }
            "textDocument/formatting"
            | "textDocument/rangeFormatting"
            | "textDocument/onTypeFormatting" => {
                // Built-in languages are not all laid out by braces alone.
                if uri::to_path(&uri).is_some_and(|path| self.registry.is_builtin(&path)) {
                    return Ok(json!([]));
                }
                let Some(analysis) = self.current(&uri) else {
                    return Ok(json!([]));
                };
                let line =
                    |p: &Value| u32::try_from(p["line"].as_u64().unwrap_or(0)).unwrap_or(u32::MAX);
                let (first, last) = match method {
                    "textDocument/rangeFormatting" => (
                        line(&params["range"]["start"]),
                        line(&params["range"]["end"]),
                    ),
                    "textDocument/onTypeFormatting" => {
                        (line(&params["position"]), line(&params["position"]))
                    }
                    _ => (0, u32::MAX),
                };
                let tab_size =
                    u32::try_from(params["options"]["tabSize"].as_u64().unwrap_or(2)).unwrap_or(2);
                let spaces = params["options"]["insertSpaces"].as_bool().unwrap_or(true);
                // Typing `}` reindents its line only; the file end is left alone.
                let end_of_file = method != "textDocument/onTypeFormatting";
                Ok(Value::Array(crate::format::edits(
                    analysis,
                    first,
                    last,
                    tab_size,
                    spaces,
                    end_of_file,
                )))
            }
            "textDocument/codeAction" => {
                let Some(analysis) = self.current(&uri) else {
                    return Ok(json!([]));
                };
                let at = |key: &str| {
                    let p = &params["range"][key];
                    let line = u32::try_from(p["line"].as_u64().unwrap_or(0)).unwrap_or(u32::MAX);
                    let character =
                        u32::try_from(p["character"].as_u64().unwrap_or(0)).unwrap_or(u32::MAX);
                    analysis.lines.offset(line, character)
                };
                let only: Vec<String> = params["context"]["only"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|k| k.as_str().map(str::to_owned))
                    .collect();
                let (start, end) = (at("start"), at("end"));
                let mut actions = crate::actions::actions(analysis, &uri, start, end, &only);
                if let Some(items) = actions.as_array_mut() {
                    items.extend(
                        self.project_action_context()
                            .actions(&uri, start, end, &only),
                    );
                }
                Ok(actions)
            }
            "textDocument/inlayHint" => {
                let Some(analysis) = self.current(&uri) else {
                    return Ok(json!([]));
                };
                let position = |key: &str| {
                    let p = &params["range"][key];
                    let line = u32::try_from(p["line"].as_u64().unwrap_or(0)).unwrap_or(u32::MAX);
                    let character =
                        u32::try_from(p["character"].as_u64().unwrap_or(0)).unwrap_or(u32::MAX);
                    analysis.lines.offset(line, character)
                };
                let (start, end) = (position("start"), position("end"));
                let hints: Vec<Value> = analysis
                    .values
                    .iter()
                    .filter(|hint| start <= hint.offset && hint.offset <= end)
                    .map(|hint| {
                        let (line, character) = analysis.lines.position(hint.offset);
                        let position = json!({"line":line,"character":character});
                        let mut value =
                            json!({"position":position,"label":hint.label,"paddingLeft":true});
                        if let Some(text) = &hint.insert {
                            value["textEdits"] =
                                json!([{"range":{"start":position,"end":position},"newText":text}]);
                        }
                        value
                    })
                    .collect();
                Ok(Value::Array(hints))
            }
            "nitride/languageExtensions" => {
                // File extensions that languages claim (from manifests and signed
                // grammars); the client routes those files here.
                if std::mem::take(&mut self.reload) {
                    self.reload_languages()
                        .map_err(|e| (INVALID_REQUEST, e.to_string()))?;
                }
                let mut extensions = self.registry.extensions();
                extensions.sort_unstable();
                extensions.dedup();
                Ok(json!(extensions))
            }
            "workspace/symbol" => {
                let query = params["query"].as_str().unwrap_or_default().to_owned();
                if std::mem::take(&mut self.reload) {
                    self.reload_languages()
                        .map_err(|e| (INVALID_REQUEST, e.to_string()))?;
                }
                for uri in std::mem::take(&mut self.pending) {
                    self.analyze(&uri)
                        .map_err(|e| (INVALID_REQUEST, e.to_string()))?;
                }
                if self.grammars.is_none() {
                    let mut paths: Vec<PathBuf> = Vec::new();
                    for language in self.registry.languages() {
                        let entry = &language.entry;
                        for grammar in entry.grammars.iter().chain(&entry.catalogs) {
                            if !paths.iter().any(|p| crate::registry::same_file(p, grammar)) {
                                paths.push(grammar.clone());
                            }
                        }
                    }
                    let buffers = self.buffers();
                    let uri_of = self.uri_of();
                    self.grammars = Some(grammar_index::build(
                        &paths,
                        &|p: &Path| buffers.get(p),
                        &uri_of,
                    ));
                }
                let grammars = self.grammars.as_ref().expect("just built");
                let open = self.analyses.iter().map(|(u, a)| (u.as_str(), a.as_ref()));
                Ok(navigation::workspace_symbols(grammars, open, &query))
            }
            _ => Err((METHOD_NOT_FOUND, "method not found".into())),
        }
    }

    fn project_action_context(&self) -> crate::project_actions::Context<'_> {
        crate::project_actions::Context {
            documents: &self.documents,
            registry: &self.registry,
            roots: &self.folders,
            create: self.project_create,
            resolve: self.action_resolve,
        }
    }

    /// The byte offset of the request's position in an up-to-date analysis,
    /// with the grammar index when the document is a grammar.
    fn located(&mut self, uri: &str, params: &Value) -> Option<(u32, Option<IndexedGrammar>)> {
        let line = params["position"]["line"].as_u64()? as u32;
        let character = params["position"]["character"].as_u64()? as u32;
        let analysis = self.current(uri)?;
        if line >= analysis.lines.line_count() {
            return None;
        }
        let offset = analysis.lines.offset(line, character);
        if let Some((index, file)) = self.navigation_grammars.get(uri) {
            return Some((offset, Some((index.clone(), *file))));
        }
        if uri.starts_with("nitride-lib:") {
            let source = nitride_prepare::stdlib::source(uri)?;
            let library = nitride_prepare::stdlib::libraries()
                .iter()
                .find(|l| l.sources.iter().any(|s| s.uri == source.uri))?;
            let mut index = grammar_index::build(&[], &|_| None, &|_| String::new());
            index.add_libraries(&[*library]);
            let file = index.files.iter().position(|f| f.uri == uri)?;
            let index = Arc::new(index);
            self.navigation_grammars
                .insert(uri.into(), (index.clone(), file));
            return Some((offset, Some((index, file))));
        }
        let path = uri::to_path(uri)?;
        // A grammar or catalog by name, a grammar by signature, or a signed
        // grammar's declaring file.
        let analysis = &self.analyses[uri];
        let is_grammar = path
            .extension()
            .is_some_and(|e| e == "ngr" || e == "ncatalog")
            || !analysis.outline.is_empty()
            || self.registry.signed_at(&path).is_some();
        let grammar = is_grammar.then(|| {
            let buffers = self.buffers();
            let mut set = self.registry.grammar_set(&path);
            let mut libraries = self.registry.libraries_at(&path);
            if self.registry.using_grammar(&path).next().is_none()
                && self.registry.using_catalog(&path).next().is_none()
                && let Some((manifest, entry)) = crate::manifest::language_beside(
                    &path,
                    &|p| buffers.get(p),
                    self.registry.natives(),
                )
            {
                let text = buffers
                    .get(&manifest)
                    .or_else(|| std::fs::read_to_string(&manifest).ok())
                    .unwrap_or_default();
                let source = nitride_prepare::Source {
                    path: manifest.display().to_string(),
                    text,
                };
                libraries = nitride_prepare::resolve_libraries(&source, &entry.libraries)
                    .unwrap_or_default();
                set = entry.grammars.into_iter().chain(entry.catalogs).collect();
            }
            let uri_of = self.uri_of();
            let mut index = grammar_index::build(&set, &|p: &Path| buffers.get(p), &uri_of);
            index.add_libraries(&libraries);
            let file = index.file(&path)?;
            Some((Arc::new(index), file))
        });
        let result = match grammar {
            Some(None) => None,
            Some(Some(grammar)) => Some((offset, Some(grammar))),
            None => Some((offset, None)),
        };
        if let Some((_, Some((index, file)))) = &result {
            self.navigation_grammars
                .insert(uri.into(), (index.clone(), *file));
        }
        result
    }

    /// The declarations a program's literal or built-in name at `offset`
    /// stands for, with the span of that name: catalog operations, a catalog
    /// built-in, or a rewrite's grammar function (else its rule alternative).
    fn catalog_definition(&self, uri: &str, offset: u32) -> Option<([u32; 2], Vec<Value>)> {
        let index = &self.analyses.get(uri)?.index;
        let (span, wanted): ([u32; 2], Vec<(&'static str, String)>) =
            if let Some(used) = index.operation_at(offset) {
                let kind = if used.rewrite { "rule" } else { "member" };
                let ids = used.ids.iter().map(|id| (kind, id.clone())).collect();
                (used.span, ids)
            } else if let Some(crate::index::Target::Builtin(i)) = index.at(offset) {
                let builtin = &index.builtins[i];
                (builtin.span, vec![("builtin", builtin.name.clone())])
            } else {
                return None;
            };
        let path = uri::to_path(uri)?;
        let language = self.registry.workspace_language(&path)?;
        let set: Vec<PathBuf> = language
            .entry
            .catalogs
            .iter()
            .chain(&language.entry.grammars)
            .cloned()
            .collect();
        let buffers = self.buffers();
        let uri_of = self.uri_of();
        let mut grammars = grammar_index::build(&set, &|p: &Path| buffers.get(p), &uri_of);
        if let Some(first) = language.entry.catalogs.first() {
            grammars.add_libraries(&self.registry.libraries_at(first));
        }
        let mut locations = Vec::new();
        for (kind, name) in wanted {
            let Some(member) = grammars.catalog_member(kind, &name) else {
                continue;
            };
            // A rewrite goes to the first of its targets that resolves.
            if kind == "rule" && !locations.is_empty() {
                break;
            }
            let file = &grammars.files[member.file];
            if file.uri.starts_with("nitride-lib:") && !self.library_documents {
                continue;
            }
            let span = member.item.name_span.map(|v| v as u32);
            let location =
                json!({"uri": file.uri, "range": range(&LineIndex::new(&file.text), span)});
            if !locations.contains(&location) {
                locations.push(location);
            }
        }
        (!locations.is_empty()).then_some((span, locations))
    }

    /// Syntax projection using the same open grammar buffers
    /// and resolved language as diagnostics. Offsets are UTF-8 bytes.
    fn syntax_tokens(&mut self, uri: &str, params: &Value) -> Result<Value, (i64, String)> {
        let (path, text) = syntax_projection::input(uri, params)?;
        if std::mem::take(&mut self.reload) {
            self.reload_languages()
                .map_err(|error| (INVALID_REQUEST, error.to_string()))?;
        }
        match syntax_projection::language(&self.registry, &path) {
            Some(language) => {
                syntax_projection::project(&language, text, self.analyses.get(uri).map(Arc::as_ref))
            }
            None => Ok(json!({"nodes":[]})),
        }
    }

    /// A named literal token in a workspace language can open its grammar declaration.
    fn syntax_definition(&self, uri: &str, offset: u32) -> Option<([u32; 2], Value)> {
        let tree = self.analyses.get(uri)?.tree.as_ref()?;
        let path = uri::to_path(uri)?;
        let language = self.registry.workspace_language(&path)?;
        let (rule, origin) = tree.nodes.iter().find_map(|node| {
            if !(node.span[0]..node.span[1]).contains(&offset) {
                return None;
            }
            let rule = &tree.grammar.language().rules[node.rule as usize];
            (rule.lexical && matches!(rule.expr, nitride_core::Expr::Literal(_)))
                .then_some((rule.name, node.span))
        })?;
        let buffers = self.buffers();
        let uri_of = self.uri_of();
        let mut index =
            grammar_index::build(&language.entry.grammars, &|p| buffers.get(p), &uri_of);
        if self.library_documents
            && let Some(first) = language.entry.grammars.first()
        {
            index.add_libraries(&self.registry.libraries_at(first));
        }
        let definition = index.definition(rule, "")?;
        let file = &index.files[definition.file];
        let span = definition.item.name_span.map(|v| v as u32);
        Some((
            origin,
            json!({"uri":file.uri,"range":range(&LineIndex::new(&file.text), span)}),
        ))
    }

    /// The file, language file or start rule named at a position of a `.nproj`.
    fn project_definition(&mut self, uri: &str, params: &Value, links: bool) -> Option<Value> {
        let line = params["position"]["line"].as_u64()? as u32;
        let character = params["position"]["character"].as_u64()? as u32;
        let offset = self.current(uri)?.lines.offset(line, character) as usize;
        let path = uri::to_path(uri)?;
        let buffers = self.buffers();
        let source = nitride_prepare::Source {
            path: path.to_string_lossy().into_owned(),
            text: buffers.get(&path)?,
        };
        let references = nitride_prepare::project_references(&source).ok()?;
        let (at, span) = references.iter().find_map(|r| {
            let span = crate::project_assist::reference_span(&source.text, r);
            (span[0] <= offset && offset <= span[1]).then_some((r, span))
        })?;
        let result = |target| {
            navigation::definition_locations(
                &self.analyses[uri],
                span.map(|n| n as u32),
                vec![target],
                links,
            )
        };
        if let Some(library) = &at.library {
            if !self.library_documents {
                return None;
            }
            let source = nitride_prepare::stdlib::find(&library.name, &library.version)?
                .sources
                .first()?;
            return Some(result(
                json!({"uri":source.uri,"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}}}),
            ));
        }
        let uri_of = self.uri_of();
        if let Some(target) = &at.target {
            let start = json!({"line":0,"character":0});
            return Some(result(
                json!({"uri":uri_of(target),"range":{"start":start,"end":start}}),
            ));
        }
        let open = |p: &Path| buffers.get(p);
        let resolved =
            crate::manifest::resolve_language(&source, &open, self.registry.natives()).ok();
        // Direct inputs still support navigation when a manifest is invalid.
        let grammars = resolved
            .as_ref()
            .map(|project| project.grammars.clone())
            .unwrap_or_else(|| {
                references
                    .iter()
                    .filter(|r| r.kind == "grammar")
                    .filter_map(|r| r.target.clone())
                    .collect()
            });
        let mut index = grammar_index::build(&grammars, &open, &uri_of);
        if self.library_documents
            && let Some(project) = resolved
            && let Ok(libraries) = nitride_prepare::resolve_libraries(&source, &project.libraries)
        {
            index.add_libraries(&libraries);
        }
        let rule = index.definition(&at.text, "")?;
        let file = &index.files[rule.file];
        let span = rule.item.name_span.map(|v| v as u32);
        Some(result(
            json!({"uri":file.uri,"range":range(&LineIndex::new(&file.text), span)}),
        ))
    }

    fn current(&mut self, uri: &str) -> Option<&Analysis> {
        if let Some(source) = nitride_prepare::stdlib::source(uri) {
            if !self.analyses.contains_key(uri) {
                self.analyses
                    .insert(uri.into(), Arc::new(analysis::library(uri, source.text)));
            }
            return self.analyses.get(uri).map(Arc::as_ref);
        }
        // A request can arrive before the debounce elapses: load languages first.
        if std::mem::take(&mut self.reload) {
            self.reload_languages().ok()?;
        }
        if self.pending.remove(uri) {
            // Diagnostics are published as part of this analysis.
            self.analyze(uri).ok()?;
        }
        self.analyses.get(uri).map(Arc::as_ref)
    }

    fn notification(&mut self, method: &str, params: Value) -> io::Result<bool> {
        if self.shutdown && method != "exit" && method != "$/cancelRequest" {
            return Ok(false);
        }
        if params["textDocument"]["uri"]
            .as_str()
            .is_some_and(|u| u.starts_with("nitride-lib:"))
        {
            return Ok(false);
        }
        match method {
            "exit" => return Ok(self.terminate()),
            "$/cancelRequest" => self.cancel_request(&params["id"])?,
            "initialized" if self.reload => self.schedule_languages(),
            "workspace/didChangeWatchedFiles" => {
                // The client watches every file; only some change the languages.
                let mut relevant = false;
                for change in params["changes"].as_array().into_iter().flatten() {
                    let Some(path) = change["uri"].as_str().and_then(uri::to_path) else {
                        continue;
                    };
                    let kind = change["type"].as_u64().unwrap_or(2);
                    relevant = relevant
                        || crate::registry::watched_change_matters(&self.registry, &path, kind);
                    self.queue_disk_source(&path);
                    self.changed_program(&uri::from_path(&path))?;
                    if crate::program::config_path(&self.registry)
                        .is_some_and(|config| crate::registry::same_file(&config, &path))
                    {
                        self.publish_program_config()?;
                    }
                }
                self.changed_languages(relevant)?;
                if relevant {
                    self.schedule_languages();
                }
            }
            "workspace/didChangeWorkspaceFolders" => {
                let folders = |key: &str| -> Vec<PathBuf> {
                    params["event"][key]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|f| f["uri"].as_str().and_then(uri::to_path))
                        .collect()
                };
                let removed = folders("removed");
                self.folders.retain(|f| !removed.contains(f));
                self.folders.extend(folders("added"));
                self.workspace_folders_changed = true;
                self.changed_languages(true)?;
                self.schedule_languages();
            }
            "textDocument/didOpen" => {
                let document = &params["textDocument"];
                if let (Some(uri), Some(text)) =
                    (document["uri"].as_str(), document["text"].as_str())
                {
                    let version = document["version"].as_i64().unwrap_or(0) as i32;
                    self.documents.insert(
                        uri.into(),
                        Document {
                            text: text.into(),
                            version,
                        },
                    );
                    self.pending.insert(uri.into());
                    if let Some(path) = uri::to_path(uri) {
                        let disk_uri = grammar_index::default_uri(&path);
                        self.disk_pending.remove(&disk_uri);
                        self.cancel_disk_job(&disk_uri);
                    }
                    self.changed_document(uri)?;
                    self.changed_program(uri)?;
                    // Grammars and signed grammars are language inputs.
                    let input = language_input(&self.registry, uri);
                    if input {
                        self.input_documents.insert(uri.into());
                    } else {
                        self.input_documents.remove(uri);
                    }
                    let language_changed = input || crate::signed::declares_grammar(text);
                    self.changed_languages(language_changed)?;
                    self.schedule_document(uri);
                    if language_changed {
                        self.schedule_languages();
                    }
                }
            }
            "textDocument/didChange" => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
                let version = params["textDocument"]["version"]
                    .as_i64()
                    .and_then(|v| i32::try_from(v).ok());
                let input = self.input_documents.contains(uri);
                if let (Some(document), Some(version)) = (self.documents.get_mut(uri), version) {
                    let was_signed = crate::signed::declares_grammar(&document.text);
                    if document.apply(version, &params["contentChanges"]) {
                        let language_changed =
                            input || was_signed || crate::signed::declares_grammar(&document.text);
                        self.pending.insert(uri.into());
                        self.changed_document(uri)?;
                        self.changed_program(uri)?;
                        self.changed_languages(language_changed)?;
                        self.schedule_document(uri);
                        if language_changed {
                            self.schedule_languages();
                        }
                    }
                }
            }
            "textDocument/didClose" => {
                let uri = params["textDocument"]["uri"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let closed = self.documents.remove(&uri);
                self.pending.remove(&uri);
                self.timing.forget(&uri);
                if closed.is_some() {
                    self.changed_document(&uri)?;
                    self.changed_program(&uri)?;
                    self.close_document_diagnostics(&uri)?;
                }
                // The file on disk replaces the closed buffer.
                let reload = self.input_documents.remove(&uri)
                    || language_input(&self.registry, &uri)
                    || closed.is_some_and(|d| crate::signed::declares_grammar(&d.text));
                self.changed_languages(reload)?;
                if reload {
                    self.schedule_languages();
                }
            }
            _ => {}
        }
        Ok(false)
    }

    /// Brings every pending document's analysis up to date.
    fn flush(&mut self) -> io::Result<()> {
        if self.jobs.worker.is_some() {
            return self.expedite(None);
        }
        self.timing.clear();
        if std::mem::take(&mut self.reload) {
            self.reload_languages()?;
        }
        for uri in std::mem::take(&mut self.pending) {
            self.analyze(&uri)?;
        }
        for uri in std::mem::take(&mut self.disk_pending) {
            let analysis = self.disk_source(&uri).and_then(|path| {
                let text = std::fs::read_to_string(&path).ok()?;
                analysis::analyze(&self.registry, &path, &text, &|_| None)
            });
            self.commit_disk_diagnostics(&uri, analysis.as_ref())?;
        }
        Ok(())
    }

    /// Re-analyses one open document and publishes its diagnostics.
    fn analyze(&mut self, uri: &str) -> io::Result<()> {
        let (Some(document), Some(path)) = (self.documents.get(uri), uri::to_path(uri)) else {
            return Ok(());
        };
        let buffers = self.buffers();
        let analysis = analysis::analyze_incremental(
            &self.registry,
            &path,
            &document.text,
            &|p: &Path| buffers.get(p),
            self.analyses.get(uri).map(Arc::as_ref),
        );
        self.commit_analysis(uri, analysis)
    }

    fn commit_analysis(&mut self, uri: &str, analysis: Option<Analysis>) -> io::Result<()> {
        let had_disk_diagnostics = uri::to_path(uri).is_some_and(|path| {
            self.disk_published
                .remove(&grammar_index::default_uri(&path))
        });
        match analysis {
            Some(analysis) => {
                let diagnostics = analysis
                    .problems
                    .iter()
                    .map(|p| {
                        let mut d = problem_diagnostic(&analysis.lines, p);
                        if uri.ends_with(".nproj") {
                            let source=nitride_prepare::Source {path:uri::to_path(uri).map(|p|p.display().to_string()).unwrap_or_default(),text:analysis.lines.text().into()};
                            let issues=nitride_prepare::authoring::project_issues(&source,&|p|self.buffers().get(p).is_some()||p.exists());
                            if let Some(issue)=issues.iter().find(|i|i.span.map(|b|b as u32)==p.span) {
                                d["code"]=json!(issue.code);
                                d["data"]=json!({"kind":issue.code,"project":uri,"target":issue.target.as_ref().map(|p|uri::from_path(p)),"version":self.documents.get(uri).map(|d|d.version)});
                            }
                        }
                        d
                    })
                    .collect();
                self.analyses.insert(uri.to_owned(), Arc::new(analysis));
                self.publish(uri, diagnostics)
            }
            None if self.analyses.remove(uri).is_some() || had_disk_diagnostics => {
                self.publish(uri, vec![])
            }
            None => Ok(()),
        }
    }

    /// Names a file for the client: the URI it opened the file under, else
    /// the normalized path's.
    fn uri_of(&self) -> Box<dyn Fn(&Path) -> String> {
        let open: Vec<(PathBuf, String)> = self
            .documents
            .keys()
            .filter_map(|u| Some((uri::to_path(u)?, u.clone())))
            .collect();
        Box::new(move |path: &Path| {
            open.iter()
                .find(|(p, _)| crate::registry::same_file(p, path))
                .map_or_else(|| grammar_index::default_uri(path), |(_, u)| u.clone())
        })
    }

    /// Open buffers by path.
    fn buffers(&self) -> Buffers {
        Buffers(
            self.documents
                .iter()
                .filter_map(|(u, d)| Some((canonical(&uri::to_path(u)?), d.text.clone())))
                .collect(),
        )
    }

    fn reload_languages(&mut self) -> io::Result<()> {
        self.grammars = None;
        self.navigation_grammars.clear();
        let buffers = self.buffers();
        let open_paths: Vec<PathBuf> = self
            .documents
            .keys()
            .filter_map(|u| uri::to_path(u))
            .collect();
        let before = self.registry.clone();
        let old_inputs = std::mem::take(&mut self.input_documents);
        let changed =
            self.registry
                .reload_with(&self.folders, &|path: &Path| buffers.get(path), &open_paths);
        let inputs = crate::registry::LanguageInputs::new(&self.registry);
        self.input_documents = self
            .documents
            .keys()
            .filter(|uri| inputs.contains(&document_path(uri)))
            .cloned()
            .collect();
        let mut published = Vec::new();
        for manifest in self.registry.manifests() {
            let text = buffers
                .get(&manifest.path)
                .or_else(|| std::fs::read_to_string(&manifest.path).ok())
                .unwrap_or_default();
            let lines = LineIndex::new(&text);
            let diagnostics: Vec<_> = manifest
                .errors
                .iter()
                .map(|e| diagnostic(&lines, e.span, 1, &e.message))
                .collect();
            published.push((uri::from_path(&manifest.path), diagnostics));
        }
        for (uri, diagnostics) in published {
            self.publish(&uri, diagnostics)?;
        }
        self.publish_program_config()?;
        let folders_changed = std::mem::take(&mut self.workspace_folders_changed);
        if changed || folders_changed {
            let affected: Vec<_> = self
                .documents
                .iter()
                .filter_map(|(uri, document)| {
                    let path = uri::to_path(uri)?;
                    // Authoring documents can refer across profiles. Signed
                    // documents resolve by name or path instead of suffix.
                    let affected = self.input_documents.contains(uri)
                        || old_inputs.contains(uri)
                        || document.text.contains("#!nitrogen")
                        || self.registry.program_changed(&before, &path);
                    affected.then(|| uri.clone())
                })
                .collect();
            // Documents already waiting for their own edits retain their
            // quiet periods. The reload itself has already been debounced.
            let newly_pending: Vec<_> = affected
                .iter()
                .filter(|uri| self.pending.insert((*uri).clone()))
                .map(String::as_str)
                .collect();
            self.timing
                .expedite(newly_pending.into_iter(), Instant::now());
            self.refresh_disk_sources(&before, folders_changed);
        }
        Ok(())
    }

    // Some clients do not notify us about a closed configuration. A fresh
    // document request must notice its creation, repair, reorder or removal,
    // even if the previous analysis was independent (and had no Group).
    fn refresh_closed_program_config(&mut self) -> io::Result<()> {
        let Some(path) = crate::program::config_path(&self.registry) else {
            return Ok(());
        };
        let uri = uri::from_path(&path);
        if self.documents.contains_key(&uri) {
            return Ok(());
        }
        let text = std::fs::read_to_string(&path).ok();
        if self
            .program_config_snapshot
            .as_ref()
            .is_some_and(|(previous, contents)| previous == &path && contents == &text)
        {
            return Ok(());
        }
        self.changed_program(&uri)?;
        self.publish_program_config()
    }

    fn publish_program_config(&mut self) -> io::Result<()> {
        let config = crate::program::config_path(&self.registry);
        let next = config.as_ref().map(|path| uri::from_path(path));
        if self.program_config_published != next {
            if let Some(old) = self.program_config_published.take() {
                self.publish(&old, vec![])?;
            }
        }
        let (Some(path), Some(uri)) = (config, next) else {
            self.program_config_snapshot = None;
            return Ok(());
        };
        if self.documents.contains_key(&uri) {
            return Ok(());
        }
        let text = std::fs::read_to_string(&path).ok();
        self.program_config_snapshot = Some((path.clone(), text.clone()));
        if let Some(text) = text {
            let buffers = self.buffers();
            if let Some(analysis) =
                crate::program::analyze(&self.registry, &path, &text, &|p| buffers.get(p))
            {
                let diagnostics = analysis
                    .problems
                    .iter()
                    .map(|p| problem_diagnostic(&analysis.lines, p))
                    .collect();
                self.publish(&uri, diagnostics)?;
                self.program_config_published = Some(uri);
            }
        } else if self.program_config_published.take().is_some() {
            self.publish(&uri, vec![])?;
        }
        Ok(())
    }

    pub fn publish(&mut self, uri: &str, diagnostics: Vec<Value>) -> io::Result<()> {
        let mut params = json!({"uri":uri,"diagnostics":diagnostics});
        if let Some(document) = self.documents.get(uri) {
            params["version"] = json!(document.version);
        }
        self.send(
            json!({"jsonrpc":"2.0","method":"textDocument/publishDiagnostics", "params":params}),
        )
    }
}

/// Open editor buffers, keyed so that every spelling of a file finds it: a
/// manifest's `sub/../x.ngr`, or `C:\\x` against a `file:///c%3A/x` URI.
struct Buffers(HashMap<PathBuf, String>);

impl Buffers {
    fn get(&self, path: &Path) -> Option<String> {
        self.0.get(&canonical(path)).cloned()
    }
}

pub(crate) fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

/// Whether a document is an input of workspace languages.
fn language_input(registry: &Registry, uri: &str) -> bool {
    crate::registry::language_input_path(registry, &document_path(uri))
}

fn document_path(uri: &str) -> PathBuf {
    uri::to_path(uri).unwrap_or_else(|| PathBuf::from(uri))
}

pub fn range(lines: &LineIndex, span: [u32; 2]) -> Value {
    let (sl, sc) = lines.position(span[0]);
    let (el, ec) = lines.position(span[1].max(span[0]));
    json!({"start":{"line":sl,"character":sc},"end":{"line":el,"character":ec}})
}

fn problem_diagnostic(lines: &LineIndex, problem: &analysis::Problem) -> Value {
    let mut value = diagnostic(lines, problem.span, problem.severity, &problem.message);
    if let Some(code) = &problem.code {
        value["code"] = json!(code);
    }
    value
}

/// An LSP diagnostic; severity 1 is an error, 2 a warning.
pub fn diagnostic(lines: &LineIndex, span: [u32; 2], severity: u8, message: &str) -> Value {
    json!({"range":range(lines, span),"severity":severity,"source":"nitride","message":message})
}

#[cfg(test)]
mod scheduling_tests {
    use super::*;

    #[test]
    fn unrelated_stale_and_invalid_notifications_keep_the_edit_deadline() {
        let mut server = Server::new(
            Vec::new(),
            &ServeOptions {
                debounce: Duration::from_millis(20),
                ..Default::default()
            },
        );
        let uri = "file:///document.simple";
        server
            .notification(
                "textDocument/didOpen",
                json!({"textDocument":{
            "uri":uri,"version":1,"text":"ok"}}),
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        server.timing.documents.insert(uri.into(), deadline);
        for (method, params) in [
            ("$/cancelRequest", json!({"id":7})),
            (
                "workspace/didChangeWatchedFiles",
                json!({"changes":[{"uri":"file:///unrelated.txt","type":2}]}),
            ),
            (
                "textDocument/didChange",
                json!({"textDocument":{"uri":uri,"version":1},"contentChanges":[{"text":"stale"}]}),
            ),
            (
                "textDocument/didChange",
                json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{
                "range":{"start":{"line":2,"character":0},"end":{"line":2,"character":1}},"text":"invalid"}]}),
            ),
        ] {
            server.notification(method, params).unwrap();
            assert_eq!(
                server.timing.documents.get(uri),
                Some(&deadline),
                "{method}"
            );
        }
        assert_eq!(server.documents[uri].text, "ok");
        server
            .notification(
                "textDocument/didChange",
                json!({"textDocument":{"uri":uri,"version":2},
            "contentChanges":[{"text":"updated"}]}),
            )
            .unwrap();
        assert_ne!(server.timing.documents.get(uri), Some(&deadline));
        assert_eq!(server.documents[uri].text, "updated");
    }

    #[test]
    fn initial_reload_waits_for_the_initialized_notification() {
        let mut server = Server::new(
            Vec::new(),
            &ServeOptions {
                debounce: Duration::from_millis(20),
                ..Default::default()
            },
        );
        server.initialize(&json!({}));
        assert!(server.reload);
        assert!(server.timing.reload.is_none());
        server.notification("initialized", json!({})).unwrap();
        assert!(server.timing.reload.is_some());
    }

    #[test]
    fn selecting_a_builtin_language_version_preserves_the_value_evaluator() {
        static BUILTINS: crate::Builtins = crate::Builtins {
            languages: &[],
            files: &[],
            versioned: None,
            outline: &[],
        };
        let mut server = Server::new(
            Vec::new(),
            &ServeOptions {
                builtins: Some(&BUILTINS),
                ..Default::default()
            },
        );
        server.registry.value_evaluator = Some(|_, _| None);
        server.initialize(&json!({"initializationOptions": {"languageVersion": "unknown"}}));
        assert!(server.notice.is_some());
        assert!(server.registry.value_evaluator.is_some());
    }
}

#[cfg(test)]
mod async_tests;

#[cfg(test)]
mod navigation_cache_tests {
    use super::*;

    #[test]
    fn navigation_reuses_grammar_index_until_document_changes() {
        let uri = "file:///nitride-navigation-cache.ngr";
        let text = "syntax module Example { function Identity(word: Grammar.Text): Grammar.Rule = word; token Word = Identity(\"word\"); }";
        let mut server = Server::new(
            Vec::new(),
            &ServeOptions {
                debounce: Duration::ZERO,
                ..Default::default()
            },
        );
        server
            .notification(
                "textDocument/didOpen",
                json!({"textDocument":{"uri":uri,"version":1,"text":text}}),
            )
            .unwrap();
        let params =
            json!({"position":{"line":0,"character":text.find("Identity(\"word\")").unwrap()}});
        let (_, Some((first, _))) = server.located(uri, &params).unwrap() else {
            panic!("grammar index")
        };
        let (_, Some((second, _))) = server.located(uri, &params).unwrap() else {
            panic!("grammar index")
        };
        assert_eq!(
            first.files.as_ptr(),
            second.files.as_ptr(),
            "repeated navigation should share the parsed grammar files"
        );
        let changed = text.replace("Identity", "Changed");
        server
            .notification(
                "textDocument/didChange",
                json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":changed}]}),
            )
            .unwrap();
        let (_, Some((third, _))) = server.located(uri, &params).unwrap() else {
            panic!("updated grammar index")
        };
        assert_ne!(
            first.files.as_ptr(),
            third.files.as_ptr(),
            "an edit must invalidate the cached index"
        );
        assert!(third.files[0].text.contains("function Changed("));
    }
}
