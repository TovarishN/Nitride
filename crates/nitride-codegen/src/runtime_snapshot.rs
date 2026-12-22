//! Owning handles for snapshots of languages prepared at runtime.
//!
//! The cell keeps language tables alive; its dependent store borrows them.
//! Handles never expose the store's lifetime. Removing the final handle frees
//! its slot, so edit history is retained only by readers that requested it.
use crate::LoadedLanguage;
use nitride_core::*;
use std::sync::{Arc, Mutex, Weak};

#[derive(Clone, Copy, Default)]
pub struct RuntimeAnalysisTimings {
    pub materialize_ns: u128,
    pub semantic_ns: u128,
}

struct SnapshotSlot<'g> {
    syntax: BorrowedParseSnapshot<'g>,
    facts: Option<Arc<SemanticFacts<'g>>>,
    previous: Option<(Arc<SemanticFacts<'g>>, TextEdit)>,
}

struct Store<'g> {
    slots: Vec<Option<SnapshotSlot<'g>>>,
    free: Vec<usize>,
}
impl<'g> Store<'g> {
    fn insert(&mut self, snapshot: SnapshotSlot<'g>) -> usize {
        if let Some(id) = self.free.pop() {
            self.slots[id] = Some(snapshot);
            id
        } else {
            self.slots.push(Some(snapshot));
            self.slots.len() - 1
        }
    }
}
type Snapshots<'g> = Mutex<Store<'g>>;
self_cell::self_cell! {
    struct Session {
        owner: Arc<LoadedLanguage>,
        #[not_covariant]
        dependent: Snapshots,
    }
}
struct Slot {
    session: Weak<Session>,
    id: usize,
}
impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(session) = self.session.upgrade() {
            session.with_dependent(|_, store| {
                let mut store = store.lock().unwrap_or_else(|e| e.into_inner());
                if store.slots[self.id].take().is_some() {
                    store.free.push(self.id);
                }
            });
        }
    }
}

/// A reader of immutable syntax retaining its runtime language owner.
/// Clones share the same reader; edits create new readers in the same session.
#[derive(Clone)]
pub struct RuntimeSnapshot {
    // Drop the slot before the strong session reference.
    slot: Arc<Slot>,
    session: Arc<Session>,
}
impl RuntimeSnapshot {
    pub fn parse(
        owner: Arc<LoadedLanguage>,
        source: &str,
        limits: Limits,
        mode: SnapshotMode,
    ) -> Result<Self, Diagnostic> {
        check_cancellation([0, 0])?;
        let session = Arc::new(Session::try_new(owner, |owner| {
            let snapshot = parse_borrowed_snapshot(owner.language(), source, limits, mode)?;
            Ok::<_, Diagnostic>(Mutex::new(Store {
                slots: vec![Some(SnapshotSlot {
                    syntax: snapshot,
                    facts: None,
                    previous: None,
                })],
                free: vec![],
            }))
        })?);
        Ok(Self::handle(session, 0))
    }

    fn handle(session: Arc<Session>, id: usize) -> Self {
        Self {
            slot: Arc::new(Slot {
                session: Arc::downgrade(&session),
                id,
            }),
            session,
        }
    }

    pub fn same_language(&self, owner: &Arc<LoadedLanguage>) -> bool {
        Arc::ptr_eq(self.session.borrow_owner(), owner)
    }

    pub fn edit(&self, edit: &TextEdit, limits: Limits) -> Result<Self, Diagnostic> {
        check_cancellation(edit.range)?;
        let id = self.session.with_dependent(|_, store| {
            let mut store = store.lock().unwrap_or_else(|e| e.into_inner());
            let snapshot = store.slots[self.slot.id]
                .as_ref()
                .expect("live snapshot slot");
            let syntax = snapshot.syntax.edit(edit, limits)?;
            let previous = snapshot
                .facts
                .as_ref()
                .map(|facts| (facts.clone(), edit.clone()));
            Ok::<_, Diagnostic>(store.insert(SnapshotSlot {
                syntax,
                facts: None,
                previous,
            }))
        })?;
        Ok(Self::handle(self.session.clone(), id))
    }

    /// Materialize a flat tree for a scoped consumer. No lock is held while
    /// the callback runs; it may inspect or edit another handle in this session.
    pub fn with_tree<R>(
        &self,
        f: impl for<'g> FnOnce(&SyntaxTree<'g>) -> R,
    ) -> Result<R, Diagnostic> {
        check_cancellation([0, 0])?;
        self.session.with_dependent(|_, store| {
            let tree = {
                let store = store.lock().unwrap_or_else(|e| e.into_inner());
                store.slots[self.slot.id]
                    .as_ref()
                    .expect("live snapshot slot")
                    .syntax
                    .materialize()?
            };
            check_cancellation([0, 0])?;
            Ok(f(&tree))
        })
    }

    /// Inspect immutable snapshot syntax without materializing a flat tree.
    /// The shared snapshot is cloned under the store lock; no lock is held
    /// during the callback, which may read or edit other handles in this session.
    pub fn with_snapshot<R>(&self, f: impl for<'g> FnOnce(&BorrowedParseSnapshot<'g>) -> R) -> R {
        self.session.with_dependent(|_, store| {
            let snapshot = {
                let store = store.lock().unwrap_or_else(|e| e.into_inner());
                store.slots[self.slot.id]
                    .as_ref()
                    .expect("live snapshot slot")
                    .syntax
                    .clone()
            };
            f(&snapshot)
        })
    }

    /// Materialize once and run the established whole-document checker,
    /// including structural checks on syntax-only languages.
    pub fn with_analyzed<R>(
        &self,
        limits: Limits,
        f: impl for<'g> FnOnce(&SyntaxTree<'g>, RecoveredAnalysis<'g>) -> R,
    ) -> Result<R, Diagnostic> {
        self.with_analyzed_timed(limits, |tree, checked, _| f(tree, checked))
    }

    /// Phase measurements for benchmark and editor diagnostics tooling.
    pub fn with_analyzed_timed<R>(
        &self,
        limits: Limits,
        f: impl for<'g> FnOnce(&SyntaxTree<'g>, RecoveredAnalysis<'g>, RuntimeAnalysisTimings) -> R,
    ) -> Result<R, Diagnostic> {
        self.analyze_timed(limits, false, f)
    }

    /// Check editor syntax, retaining semantic identities and reusable decisions
    /// for the next edit. Standalone analysis remains the comparison path.
    pub fn with_editor_analysis_timed<R>(
        &self,
        limits: Limits,
        f: impl for<'g> FnOnce(&SyntaxTree<'g>, RecoveredAnalysis<'g>, RuntimeAnalysisTimings) -> R,
    ) -> Result<R, Diagnostic> {
        self.analyze_timed(limits, true, f)
    }

    /// Facts published by editor analysis for this snapshot.
    pub fn with_semantic_facts<R>(
        &self,
        f: impl for<'g> FnOnce(Option<&SemanticFacts<'g>>) -> R,
    ) -> R {
        self.session.with_dependent(|_, store| {
            let facts = store.lock().unwrap_or_else(|e| e.into_inner()).slots[self.slot.id]
                .as_ref()
                .expect("live snapshot slot")
                .facts
                .clone();
            f(facts.as_deref())
        })
    }

    fn analyze_timed<R>(
        &self,
        limits: Limits,
        incremental: bool,
        f: impl for<'g> FnOnce(&SyntaxTree<'g>, RecoveredAnalysis<'g>, RuntimeAnalysisTimings) -> R,
    ) -> Result<R, Diagnostic> {
        self.session.with_dependent(|owner, store| {
            let started = std::time::Instant::now();
            let (parsed, previous, edit) = {
                let store = store.lock().unwrap_or_else(|e| e.into_inner());
                let slot = store.slots[self.slot.id]
                    .as_ref()
                    .expect("live snapshot slot");
                let (previous, edit) = if !incremental {
                    (None, None)
                } else if let Some(facts) = &slot.facts {
                    (Some(facts.clone()), None)
                } else {
                    slot.previous
                        .as_ref()
                        .map_or((None, None), |(facts, edit)| {
                            (Some(facts.clone()), Some(edit.clone()))
                        })
                };
                (
                    RecoveredParse {
                        tree: slot.syntax.materialize()?,
                        diagnostics: slot.syntax.diagnostics().to_vec(),
                        stats: RecoveryStats::default(),
                    },
                    previous,
                    edit,
                )
            };
            let materialize_ns = started.elapsed().as_nanos();
            check_cancellation([0, 0])?;
            let started = std::time::Instant::now();
            let (checked, facts) = if incremental {
                compile_editor_revision(
                    owner.language(),
                    &parsed.tree,
                    limits,
                    previous.as_deref(),
                    edit.as_ref(),
                )
            } else {
                (compile_recovering(owner.language(), &parsed, limits), None)
            };
            let semantic_ns = started.elapsed().as_nanos();
            check_cancellation([0, 0])?;
            let result = f(
                &parsed.tree,
                checked,
                RuntimeAnalysisTimings {
                    materialize_ns,
                    semantic_ns,
                },
            );
            if incremental {
                check_cancellation([0, 0])?;
            }
            if let Some(facts) = facts {
                let mut store = store.lock().unwrap_or_else(|e| e.into_inner());
                let slot = store.slots[self.slot.id]
                    .as_mut()
                    .expect("live snapshot slot");
                // Concurrent analyses of the same snapshot must observe the
                // same published identities. An edited handle takes this Arc.
                slot.facts.get_or_insert_with(|| Arc::new(facts));
                slot.previous = None;
            }
            Ok(result)
        })
    }

    /// The program borrows the retained language and cannot escape this callback.
    pub fn with_compiled<R>(
        &self,
        limits: Limits,
        f: impl for<'g> FnOnce(RecoveredAnalysis<'g>) -> R,
    ) -> Result<R, Diagnostic> {
        self.with_analyzed(limits, |_, checked| f(checked))
    }

    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        self.session.with_dependent(|_, store| {
            store.lock().unwrap_or_else(|e| e.into_inner()).slots[self.slot.id]
                .as_ref()
                .expect("live snapshot slot")
                .syntax
                .diagnostics()
                .to_vec()
        })
    }

    pub fn stats(&self) -> SnapshotStats {
        self.session.with_dependent(|_, store| {
            store.lock().unwrap_or_else(|e| e.into_inner()).slots[self.slot.id]
                .as_ref()
                .expect("live snapshot slot")
                .syntax
                .stats()
                .clone()
        })
    }

    pub fn storage_stats(&self) -> StorageStats {
        self.session.with_dependent(|_, store| {
            store.lock().unwrap_or_else(|e| e.into_inner()).slots[self.slot.id]
                .as_ref()
                .expect("live snapshot slot")
                .syntax
                .storage_stats()
        })
    }
}
