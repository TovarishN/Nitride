use super::grammar::{Code, Grammar, Instruction};
use super::*;
use crate::parser::shared::hash::FastMap;
use crate::parser::{ProbeHit, StrictProbe};
/// The notice for a local search that ran out of states and resumed.
pub(crate) const EXHAUSTED: &str =
    "local recovery search exhausted; resumed at a grammar continuation";
mod queue;
pub(super) mod shared;
mod source;
use source::Source;

/// Probes run under a parse context: the flags in effect where the search
/// state stands. Tokens never read context, so lexical probes pass none.
trait Probe<'g> {
    fn rule(
        &mut self,
        id: u16,
        at: usize,
        power: u32,
        context: u64,
    ) -> Result<Option<ProbeHit>, Diagnostic>;
    fn predicate(
        &mut self,
        expr: &'g Expr<'g>,
        at: usize,
        context: u64,
    ) -> Result<bool, Diagnostic>;
    fn commit(&mut self, roots: &mut [u32], keep_from: usize);
    fn work(&self) -> u64;
    fn selected(&mut self, _root: u32) {}
    fn reusable_rule(
        &mut self,
        _id: u16,
        _at: usize,
        _context: u64,
    ) -> Result<Option<ProbeHit>, Diagnostic> {
        Ok(None)
    }
    /// Whether a non-empty match of lexical rule `id` may begin with `c`.
    fn may_consume(&self, _id: u16, _c: char) -> bool {
        true
    }
    /// The end of lexical rule `id`'s match at `at`, if it matches.
    fn token_end(&mut self, id: u16, at: usize) -> Result<Option<usize>, Diagnostic> {
        Ok(self.rule(id, at, 0, 0)?.map(|hit| hit.end))
    }
}
impl<'g> Probe<'g> for StrictProbe<'g, '_> {
    fn rule(
        &mut self,
        id: u16,
        at: usize,
        power: u32,
        context: u64,
    ) -> Result<Option<ProbeHit>, Diagnostic> {
        self.rule(id, at, power, context)
    }
    fn predicate(
        &mut self,
        expr: &'g Expr<'g>,
        at: usize,
        context: u64,
    ) -> Result<bool, Diagnostic> {
        self.predicate(expr, at, context)
    }
    fn commit(&mut self, roots: &mut [u32], keep_from: usize) {
        self.commit(roots, keep_from)
    }
    fn work(&self) -> u64 {
        self.work()
    }
}

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Task<'g> {
    Rule {
        id: u16,
        power: u32,
        label: &'g str,
        expand: bool,
    },
    Expr {
        code: Code,
        owner: Option<u16>,
        power: u32,
        label: &'g str,
        /// Inside a shared context choice's body (`Rule::operand_arms`): the
        /// operand passes through choices and final sequence items.
        arms: bool,
    },
    Close {
        id: u16,
        start: usize,
        label: &'g str,
    },
    Repeat {
        code: Code,
        count: u32,
        min: u32,
        max: u32,
        label: &'g str,
    },
    AfterRepeat {
        code: Code,
        count: u32,
        min: u32,
        max: u32,
        label: &'g str,
        start: usize,
        history: u32,
    },
    Tail {
        point: u16,
        power: u32,
        label: &'g str,
        start: usize,
    },
    /// Leaves a `with` scope: the parse context reverts to `value`.
    Context {
        value: u64,
    },
    /// Ends a rule whose positive lookahead recovery assumed when `repairs`
    /// repairs had been made: the state stands only if one was made since.
    Assumed {
        repairs: u64,
    },
    End,
}

#[derive(Clone, Copy, Debug)]
enum Event<'g> {
    Open {
        id: u16,
        start: usize,
        label: &'g str,
    },
    Close {
        end: usize,
    },
    Strict {
        root: u32,
        label: &'g str,
    },
    Missing {
        expected: Expected<'g>,
        at: usize,
    },
    Skip {
        start: usize,
        end: usize,
    },
    Exhausted {
        at: usize,
    },
    Wrap {
        id: u16,
        start: usize,
        left_label: &'g str,
        label: &'g str,
    },
}

#[derive(Clone, Debug)]
struct State {
    stack: u32,
    history: u32,
    position: usize,
    cost: u32,
    skipped: usize,
    mandatory_skipped: usize,
    missing: u32,
    repairs: u64,
    clean: u32,
    origin: usize,
    prefix: Option<usize>,
    reopen_through: Option<usize>,
    /// The parse context flags in effect.
    context: u64,
}

struct Prefix<'g> {
    state: State,
    id: u16,
    power: u32,
    label: &'g str,
    furthest: usize,
    /// The furthest observation of this checkpoint or any earlier one on its
    /// chain, so a reopening walk stops once no remaining checkpoint covers
    /// the failure.
    reach: usize,
}

#[derive(PartialEq, Eq)]
struct TaskKey<'g>(Task<'g>, u32);

impl Hash for TaskKey<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // The instruction and continuation distinguish most tasks. Keep the
        // label in equality, but avoid hashing its text on the hot paths.
        let next = u64::from(self.1);
        match self.0 {
            Task::Expr {
                code,
                owner,
                power,
                arms,
                ..
            } => {
                state.write_u64(next << 32 | u64::from(code));
                state.write_u64(
                    u64::from(power) << 32
                        | u64::from(owner.map_or(0, |id| u32::from(id) + 1)) << 1
                        | u64::from(arms),
                );
            }
            Task::Rule {
                id, power, expand, ..
            } => {
                state.write_u64(next << 32 | u64::from(id));
                // Bit 18 distinguishes rules from the 17-bit optional owner
                // and the arms flag in an expression's second word.
                state.write_u64(u64::from(power) << 32 | (1 << 18) | u64::from(expand));
            }
            Task::Close { id, start, .. } => {
                // The bit above the 16-bit rule id marks a close task.
                state.write_u64(next << 32 | (1 << 16) | u64::from(id));
                state.write_usize(start);
            }
            task => {
                task.hash(state);
                state.write_u32(self.1);
            }
        }
    }
}

struct Tasks<'g> {
    nodes: Vec<(Task<'g>, u32)>,
    known: FastMap<TaskKey<'g>, u32>,
}
impl<'g> Tasks<'g> {
    fn new() -> Self {
        Self {
            nodes: vec![(Task::End, 0)],
            known: FastMap::default(),
        }
    }
    fn push(&mut self, task: Task<'g>, next: u32) -> u32 {
        *self.known.entry(TaskKey(task, next)).or_insert_with(|| {
            let id = self.nodes.len() as u32;
            self.nodes.push((task, next));
            id
        })
    }
}

type Rank = (
    std::cmp::Reverse<u32>,
    std::cmp::Reverse<usize>,
    std::cmp::Reverse<u32>,
    usize,
);
type StateKey = (u32, usize, usize, Option<usize>, u64);
type RepairRank = (u32, usize, u32);
struct Engine<'g, 'a, P> {
    language: &'g Language<'g>,
    source: Source<'a>,
    limits: Limits,
    options: RecoveryOptions,
    tables: std::sync::Arc<Tables<'g>>,
    probe: P,
    tasks: Tasks<'g>,
    history: Vec<(u32, Event<'g>)>,
    committed_history: u32,
    states: Vec<State>,
    queue: queue::Queue<Rank, usize>,
    seen: FastMap<StateKey, RepairRank>,
    stats: RecoveryStats,
    cancellation: crate::cancellation::Poll,
    epoch_states: usize,
    best: Option<State>,
    prefixes: Vec<Prefix<'g>>,
    reused_batches: u64,
    /// `starts` visit marks by code, current when equal to `start_epoch`.
    start_seen: Vec<u32>,
    start_epoch: u32,
}

pub(super) fn recover<'g>(
    language: &'g Language<'g>,
    source: &str,
    limits: Limits,
    options: RecoveryOptions,
) -> RecoveredParse<'g> {
    let mut engine = engine(
        language,
        Source::Flat(source),
        limits,
        options,
        StrictProbe::new(language, source, limits),
        std::sync::Arc::new(Tables::new(language)),
    );
    match engine.run() {
        Ok(state) => engine.finish(state, None),
        Err(error) => {
            if error.category == "cancelled" {
                return tree::fallback(language, source, error);
            }
            if let Some(state) = engine.best.clone() {
                engine.finish(state, Some(error))
            } else {
                tree::fallback(language, source, error)
            }
        }
    }
}

/// Recovery's grammar tables, derived from the language alone.
pub(crate) struct Tables<'g> {
    graph: Grammar<'g>,
    /// Distinct grammar literals, grouped by their first byte.
    literal_tokens: Vec<Vec<&'g str>>,
    character_tokens: Vec<&'g Expr<'g>>,
    lexical: Vec<u16>,
}
impl<'g> Tables<'g> {
    pub(crate) fn new(language: &'g Language<'g>) -> Self {
        let graph = Grammar::new(language);
        let mut literal_tokens = vec![Vec::new(); 256];
        let mut character_tokens = Vec::new();
        for rule in language.rules.iter().filter(|r| !r.lexical) {
            let mut pending = vec![&rule.expr];
            while let Some(expr) = pending.pop() {
                match expr {
                    Expr::Literal(s) if !s.is_empty() => {
                        let group: &mut Vec<&str> = &mut literal_tokens[s.as_bytes()[0] as usize];
                        if !group.contains(s) {
                            group.push(*s);
                        }
                    }
                    Expr::Class(_) | Expr::NotClass(_) | Expr::Any => character_tokens.push(expr),
                    Expr::Sequence(parts) | Expr::Choice(parts) => pending.extend(parts.iter()),
                    Expr::Label(_, inner)
                    | Expr::Repeat { inner, .. }
                    | Expr::Scope { inner, .. } => pending.push(inner),
                    _ => {}
                }
            }
        }
        let lexical = language
            .rules
            .iter()
            .enumerate()
            .filter(|(_, r)| r.lexical)
            .map(|(i, _)| i as u16)
            .collect();
        Self {
            graph,
            literal_tokens,
            character_tokens,
            lexical,
        }
    }
}

fn engine<'g, 'a, P: Probe<'g>>(
    language: &'g Language<'g>,
    source: Source<'a>,
    limits: Limits,
    options: RecoveryOptions,
    probe: P,
    tables: std::sync::Arc<Tables<'g>>,
) -> Engine<'g, 'a, P> {
    let mut engine = Engine {
        language,
        source,
        limits,
        options,
        tables,
        probe,
        tasks: Tasks::new(),
        history: vec![(0, Event::Close { end: 0 })],
        committed_history: 0,
        states: vec![],
        queue: queue::Queue::new(),
        seen: FastMap::default(),
        stats: RecoveryStats::default(),
        cancellation: crate::cancellation::Poll::new(),
        epoch_states: 0,
        best: None,
        prefixes: Vec::new(),
        reused_batches: 0,
        start_seen: Vec::new(),
        start_epoch: 0,
    };
    let end = engine.tasks.push(Task::End, 0);
    let stack = engine.tasks.push(
        Task::Rule {
            id: language.start,
            power: 0,
            label: "",
            expand: true,
        },
        end,
    );
    engine.enqueue(State {
        stack,
        history: 0,
        position: 0,
        cost: 0,
        skipped: 0,
        mandatory_skipped: 0,
        missing: 0,
        repairs: 0,
        clean: 0,
        origin: 0,
        prefix: None,
        reopen_through: None,
        context: 0,
    });
    engine
}

impl<'g, P: Probe<'g>> Engine<'g, '_, P> {
    fn enqueue(&mut self, state: State) {
        if state.cost > self.options.max_local_cost
            || (state.cost > 0
                && state.position.saturating_sub(state.origin) > self.options.max_local_bytes)
        {
            return;
        }
        let key = (
            state.stack,
            state.position,
            state.origin,
            state.reopen_through,
            state.context,
        );
        let rank = (
            state.cost,
            state.skipped - state.mandatory_skipped,
            state.missing,
        );
        if self.seen.get(&key).is_some_and(|old| *old <= rank) {
            return;
        }
        self.seen.insert(key, rank);
        let priority = (
            std::cmp::Reverse(state.cost),
            std::cmp::Reverse(state.skipped - state.mandatory_skipped),
            std::cmp::Reverse(state.missing),
            state.position,
        );
        let id = self.states.len();
        self.states.push(state);
        self.queue.push((priority, id));
    }
    fn event(&mut self, state: &mut State, event: Event<'g>) {
        if let Event::Strict { root, .. } = event {
            self.probe.selected(root);
        }
        let id = self.history.len() as u32;
        self.history.push((state.history, event));
        state.history = id;
    }
    fn push(&mut self, state: &mut State, task: Task<'g>) {
        state.stack = self.tasks.push(task, state.stack);
    }
    fn expr(
        &mut self,
        state: &mut State,
        code: Code,
        owner: Option<u16>,
        power: u32,
        label: &'g str,
    ) {
        self.expr_arms(state, code, owner, power, label, false);
    }
    fn expr_arms(
        &mut self,
        state: &mut State,
        code: Code,
        owner: Option<u16>,
        power: u32,
        label: &'g str,
        arms: bool,
    ) {
        self.push(
            state,
            Task::Expr {
                code,
                owner,
                power,
                label,
                arms,
            },
        );
    }
    fn budget(&self) -> u64 {
        self.limits
            .work
            .max((self.source.len() as u64).saturating_mul(self.limits.parser_work_per_byte))
    }
    fn tick(&mut self, state: &State) -> Result<(), Diagnostic> {
        self.stats.work += 1;
        self.cancellation
            .check(self.stats.work, [state.position as u32; 2])?;
        if self.stats.work.saturating_add(self.probe.work()) > self.budget() {
            return Err(Diagnostic::new(
                "limit",
                [state.position as u32; 2],
                "recovery work limit exceeded",
            ));
        }
        if state.cost > 0 {
            self.epoch_states += 1;
            self.stats.search_states += 1;
            if self.epoch_states > self.options.max_states {
                return Err(Diagnostic::new(
                    "limit",
                    [state.position as u32; 2],
                    "recovery search state limit exceeded",
                ));
            }
        }
        Ok(())
    }
    fn trivia(&mut self, state: &mut State) {
        state.position = self.source.trivia_end(state.position, self.language.trivia);
    }
    fn literal_end(&self, text: &str, at: usize) -> Option<usize> {
        let end = at.checked_add(text.len())?;
        if !self.source.matches(at, text) {
            return None;
        }
        let keyword = text.starts_with(|c: char| c.is_alphabetic() || c == '_')
            && text.chars().all(|c| c.is_alphanumeric() || c == '_');
        if keyword
            && self
                .source
                .character(end)
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            return None;
        }
        Some(end)
    }
    /// Conservative, grammar-derived FIRST test; predicates are still evaluated
    /// strictly by the interpreter. A visited set breaks nullable/ref cycles.
    fn starts(&mut self, code: Code, at: usize) -> Result<bool, Diagnostic> {
        let mut pending = vec![code];
        if self.start_epoch == u32::MAX || self.start_seen.is_empty() {
            self.start_seen = vec![0; self.tables.graph.code.len()];
            self.start_epoch = 0;
        }
        self.start_epoch += 1;
        while let Some(code) = pending.pop() {
            let seen = &mut self.start_seen[code as usize];
            if *seen == self.start_epoch {
                continue;
            }
            *seen = self.start_epoch;
            match &self.tables.graph.code[code as usize] {
                Instruction::Terminal(Expected::Literal(text), _) => {
                    if self.literal_end(text, at).is_some() {
                        return Ok(true);
                    }
                }
                Instruction::Terminal(_, expr) => {
                    if self.probe.predicate(expr, at, 0)? {
                        return Ok(true);
                    }
                }
                Instruction::Predicate(..) | Instruction::Context(_) => {}
                Instruction::Ref(id) => {
                    if self.language.rules[*id as usize].lexical {
                        if self.probe.rule(*id, at, 0, 0)?.is_some() {
                            return Ok(true);
                        }
                    } else {
                        pending.push(self.tables.graph.rules[*id as usize]);
                    }
                }
                Instruction::Sequence(parts) => {
                    for part in parts {
                        pending.push(*part);
                        if !self.nullable(*part) {
                            break;
                        }
                    }
                }
                Instruction::Choice(parts) => pending.extend(parts.iter().copied()),
                Instruction::Label(_, inner)
                | Instruction::Repeat { inner, .. }
                | Instruction::Scope { inner, .. } => pending.push(*inner),
                Instruction::Pratt { prefixes, .. } => pending.extend(
                    prefixes
                        .iter()
                        .map(|id| self.tables.graph.rules[*id as usize]),
                ),
            }
        }
        Ok(false)
    }
    fn nullable(&self, code: Code) -> bool {
        self.tables.graph.nullable[code as usize]
    }
    fn recognized_end(&mut self, at: usize) -> Result<usize, Diagnostic> {
        let mut end = at;
        // Only non-empty matches can raise the end, so a lexical rule that
        // cannot consume the next character is not probed.
        let Some(c) = self.source.character(at) else {
            return Ok(end);
        };
        let first = c.encode_utf8(&mut [0; 4]).as_bytes()[0];
        for text in &self.tables.literal_tokens[first as usize] {
            end = end.max(self.literal_end(text, at).unwrap_or(at));
        }
        for id in &self.tables.lexical {
            if !self.probe.may_consume(*id, c) {
                continue;
            }
            if let Some(token) = self.probe.token_end(*id, at)? {
                end = end.max(token);
            }
        }
        for expr in &self.tables.character_tokens {
            if self.probe.predicate(expr, at, 0)? {
                end = end.max(at + self.source.character(at).map_or(0, char::len_utf8));
            }
        }
        Ok(end)
    }
    fn skip_end(&mut self, at: usize) -> Result<usize, Diagnostic> {
        let end = self.recognized_end(at)?;
        Ok(if end > at {
            end
        } else {
            at + self.source.character(at).map_or(0, char::len_utf8)
        })
    }
    /// Puts a [`Task::Assumed`] check just before the end of the rule now
    /// being matched; false when no rule encloses the state.
    fn assume(&mut self, state: &mut State) -> bool {
        let mut pending = Vec::new();
        let mut stack = state.stack;
        loop {
            if stack == 0 {
                return false;
            }
            let (task, next) = self.tasks.nodes[stack as usize];
            if matches!(task, Task::Close { .. }) {
                break;
            }
            pending.push(task);
            stack = next;
        }
        stack = self.tasks.push(
            Task::Assumed {
                repairs: state.repairs,
            },
            stack,
        );
        for task in pending.into_iter().rev() {
            stack = self.tasks.push(task, stack);
        }
        state.stack = stack;
        true
    }
    fn repair_base(&self, state: &mut State) {
        if state.cost == 0 {
            state.origin = state.position;
        }
        state.cost += 1;
        state.repairs += 1;
        state.clean = 0;
    }
    fn checkpoint(&mut self, mut prefix: Prefix<'g>) -> usize {
        prefix.reach = prefix.state.prefix.map_or(prefix.furthest, |parent| {
            prefix.furthest.max(self.prefixes[parent].reach)
        });
        self.prefixes.push(prefix);
        self.prefixes.len() - 1
    }
    fn reopen_prefix(&mut self, state: &State) {
        let mut prefix = state.prefix;
        while let Some(index) = prefix {
            let checkpoint = &self.prefixes[index];
            if state.position > checkpoint.reach {
                break;
            }
            prefix = checkpoint.state.prefix;
            if state.position <= checkpoint.furthest {
                let mut alternative = checkpoint.state.clone();
                alternative.reopen_through = Some(checkpoint.furthest);
                let task = Task::Rule {
                    id: checkpoint.id,
                    power: checkpoint.power,
                    label: checkpoint.label,
                    expand: true,
                };
                self.push(&mut alternative, task);
                self.enqueue(alternative);
            }
        }
    }
    fn terminal_failure(
        &mut self,
        state: State,
        retry: Task<'g>,
        expected: Expected<'g>,
    ) -> Result<(), Diagnostic> {
        let recognized = state.position == self.source.len()
            || self.recognized_end(state.position)? > state.position;
        self.reopen_prefix(&state);
        // An unrecognized scalar must be deleted in every viable continuation.
        // Inserting before it only adds cost without advancing recognition.
        if recognized {
            let mut insert = state.clone();
            self.repair_base(&mut insert);
            insert.missing += 1;
            let at = insert.position;
            self.event(&mut insert, Event::Missing { expected, at });
            if let Expected::Rule(id) = expected {
                self.event(
                    &mut insert,
                    Event::Open {
                        id,
                        start: at,
                        label: match retry {
                            Task::Rule { label, .. } => label,
                            _ => "",
                        },
                    },
                );
                self.event(&mut insert, Event::Close { end: at });
            }
            self.enqueue(insert);
        }
        self.delete(state, retry)
    }
    fn delete(&mut self, mut state: State, retry: Task<'g>) -> Result<(), Diagnostic> {
        let start = state.position;
        let recognized = self.recognized_end(start)?;
        let end = if recognized > start {
            recognized
        } else {
            start + self.source.character(start).map_or(0, char::len_utf8)
        };
        if end == start {
            return Ok(());
        }
        self.repair_base(&mut state);
        state.skipped += end - start;
        if recognized == start {
            state.mandatory_skipped += end - start;
        }
        self.event(&mut state, Event::Skip { start, end });
        state.position = end;
        self.push(&mut state, retry);
        self.enqueue(state);
        Ok(())
    }
    fn run(&mut self) -> Result<State, Diagnostic> {
        loop {
            let Some((_, index)) = self.queue.pop() else {
                if self.resynchronize()? {
                    continue;
                }
                break;
            };
            let mut state = self.states[index].clone();
            if let Err(error) = self.tick(&state) {
                if error.message == "recovery search state limit exceeded"
                    && self.resynchronize()?
                {
                    continue;
                }
                return Err(error);
            }
            if self.best.as_ref().is_none_or(|best| {
                state.position > best.position
                    || (state.position == best.position
                        && (state.cost, std::cmp::Reverse(state.origin))
                            < (best.cost, std::cmp::Reverse(best.origin)))
            }) {
                self.best = Some(state.clone());
            }
            let (task, next) = self.tasks.nodes[state.stack as usize];
            state.stack = next;
            match task {
                Task::End => {
                    self.trivia(&mut state);
                    if state.position == self.source.len() {
                        return Ok(state);
                    }
                    self.delete(state, task)?;
                    continue;
                }
                Task::Context { value } => state.context = value,
                Task::Assumed { repairs } => {
                    if state.repairs == repairs {
                        continue;
                    }
                }
                Task::Rule {
                    id,
                    power,
                    label,
                    mut expand,
                } => {
                    self.trivia(&mut state);
                    let rule = &self.language.rules[id as usize];
                    // A lexical block is matched strictly, as a token is.
                    let opaque = rule.lexical || matches!(rule.expr, Expr::Lexical(_));
                    if !expand {
                        if let Some(hit) =
                            self.probe.rule(id, state.position, power, state.context)?
                        {
                            if !opaque
                                && state.reopen_through.is_some_and(|target| {
                                    hit.end < target && hit.furthest >= target
                                })
                            {
                                expand = true;
                            }
                            if !expand {
                                if !opaque && hit.furthest > hit.end {
                                    let checkpoint = Prefix {
                                        state: state.clone(),
                                        id,
                                        power,
                                        label,
                                        furthest: hit.furthest,
                                        reach: 0,
                                    };
                                    state.prefix = Some(self.checkpoint(checkpoint));
                                }
                                state.position = hit.end;
                                state.clean += 1;
                                self.event(
                                    &mut state,
                                    Event::Strict {
                                        root: hit.root,
                                        label,
                                    },
                                );
                                self.enqueue(state);
                                continue;
                            }
                        }
                    }
                    if opaque {
                        self.terminal_failure(state, task, Expected::Rule(id))?;
                        continue;
                    }
                    let start = state.position;
                    let code = self.tables.graph.rules[id as usize];
                    if let Instruction::Pratt { prefixes, .. } =
                        &self.tables.graph.code[code as usize]
                    {
                        let prefixes = *prefixes;
                        for prefix in prefixes {
                            let mut branch = state.clone();
                            self.push(
                                &mut branch,
                                Task::Tail {
                                    point: id,
                                    power,
                                    label,
                                    start,
                                },
                            );
                            self.push(
                                &mut branch,
                                Task::Rule {
                                    id: *prefix,
                                    power: self.language.rules[*prefix as usize]
                                        .precedence
                                        .saturating_add(1),
                                    label,
                                    expand: false,
                                },
                            );
                            self.enqueue(branch);
                        }
                        continue;
                    }
                    self.event(&mut state, Event::Open { id, start, label });
                    self.push(&mut state, Task::Close { id, start, label });
                    // Only the direct final part inherits the Pratt operand power,
                    // or in a shared context choice each arm's final element.
                    if rule.operand_arms {
                        self.expr_arms(&mut state, code, rule.owner, power, "", true);
                    } else if let Instruction::Sequence(parts) =
                        &self.tables.graph.code[code as usize]
                    {
                        let parts = parts.clone();
                        for (i, part) in parts.iter().enumerate().rev() {
                            self.expr(
                                &mut state,
                                *part,
                                (i + 1 == parts.len()).then_some(rule.owner).flatten(),
                                power,
                                "",
                            );
                        }
                    } else {
                        self.expr(&mut state, code, rule.owner, power, "");
                    }
                }
                Task::Close { id, start, .. } => {
                    let end = state.position;
                    self.event(&mut state, Event::Close { end });
                    if self.language.rules[id as usize].except.iter().any(|text| {
                        text.len() == state.position - start && self.source.matches(start, text)
                    }) {
                        continue;
                    }
                }
                Task::Expr {
                    code,
                    owner,
                    power,
                    label,
                    arms,
                } => {
                    // Outside a shared context choice, only a direct
                    // reference (through labels and scopes) is an operand.
                    let (arm_owner, arm_power) = if arms { (owner, power) } else { (None, 0) };
                    match &self.tables.graph.code[code as usize] {
                        Instruction::Ref(id) => self.push(
                            &mut state,
                            Task::Rule {
                                id: *id,
                                power: if self.language.operand_of(*id, owner) {
                                    power
                                } else {
                                    0
                                },
                                label,
                                expand: false,
                            },
                        ),
                        Instruction::Label(name, inner) => {
                            let (name, inner) = (*name, *inner);
                            self.expr_arms(
                                &mut state,
                                inner,
                                owner,
                                power,
                                if label.is_empty() { name } else { label },
                                arms,
                            );
                        }
                        Instruction::Sequence(parts) => {
                            let parts = parts.clone();
                            for (i, part) in parts.iter().enumerate().rev() {
                                if i + 1 == parts.len() {
                                    self.expr_arms(
                                        &mut state, *part, arm_owner, arm_power, label, arms,
                                    );
                                } else {
                                    self.expr(&mut state, *part, None, 0, label);
                                }
                            }
                        }
                        Instruction::Choice(parts) => {
                            let parts = parts.clone();
                            // Strict PEG choice commits to the first matching arm.
                            let mut selected = None;
                            for part in &parts {
                                if self
                                    .strict_expr(*part, state.position, state.context)?
                                    .is_some()
                                {
                                    selected = Some(*part);
                                    break;
                                }
                            }
                            if let Some(part) = selected {
                                self.expr_arms(&mut state, part, arm_owner, arm_power, label, arms);
                            } else {
                                for part in parts {
                                    let mut branch = state.clone();
                                    self.expr_arms(
                                        &mut branch,
                                        part,
                                        arm_owner,
                                        arm_power,
                                        label,
                                        arms,
                                    );
                                    self.enqueue(branch);
                                }
                                continue;
                            }
                        }
                        Instruction::Repeat { inner, min, max } => self.push(
                            &mut state,
                            Task::Repeat {
                                code: *inner,
                                count: 0,
                                min: *min,
                                max: *max,
                                label,
                            },
                        ),
                        Instruction::Predicate(expr, checked) => {
                            let (expr, checked) = (*expr, *checked);
                            if !self.probe.predicate(expr, state.position, state.context)? {
                                // A positive lookahead that checks a whole
                                // construct ahead fails on any damage inside
                                // it, and recovery cannot repair a predicate.
                                // When the construct begins here, assuming the
                                // lookahead is a repair: the damage is then
                                // repaired where it is, inside the construct.
                                // The assumption itself costs nothing, but the
                                // rule must then repair something: otherwise
                                // it accepted what the lookahead rejects.
                                let Some(checked) = checked else { continue };
                                let at =
                                    self.source.trivia_end(state.position, self.language.trivia);
                                if !self.starts(checked, at)? || !self.assume(&mut state) {
                                    continue;
                                }
                            }
                        }
                        Instruction::Context(flag) => {
                            if state.context & (1 << flag) == 0 {
                                continue;
                            }
                        }
                        Instruction::Scope { flag, value, inner } => {
                            let (flag, value, inner) = (*flag, *value, *inner);
                            let value_before = state.context;
                            self.push(
                                &mut state,
                                Task::Context {
                                    value: value_before,
                                },
                            );
                            if value {
                                state.context |= 1 << flag;
                            } else {
                                state.context &= !(1 << flag);
                            }
                            self.expr_arms(&mut state, inner, owner, power, label, arms);
                        }
                        Instruction::Pratt { .. } => {
                            return Err(Diagnostic::new(
                                "grammar",
                                [state.position as u32; 2],
                                "Pratt instruction outside a rule",
                            ));
                        }
                        Instruction::Terminal(expected, expr) => {
                            let (expected, expr) = (*expected, *expr);
                            self.trivia(&mut state);
                            let at = state.position;
                            let end = match expected {
                                Expected::Literal(text) => self.literal_end(text, at),
                                _ => self.probe.predicate(expr, at, 0)?.then(|| {
                                    at + self.source.character(at).map_or(0, char::len_utf8)
                                }),
                            };
                            if let Some(end) = end {
                                state.position = end;
                                state.clean += u32::from(end > at);
                            } else {
                                self.terminal_failure(state, task, expected)?;
                                continue;
                            }
                        }
                    }
                }
                Task::Repeat {
                    code,
                    count,
                    min,
                    max,
                    label,
                } => {
                    // A stable, clean list can replay already validated strict
                    // items without queueing intermediate VM tasks. Cold parsing
                    // and every repair hypothesis retain the original path.
                    if max > 1
                        && count >= min
                        && state.cost == 0
                        && self.queue.peek().is_none_or(|((cost, ..), _)| cost.0 > 0)
                    {
                        let mut inner = code;
                        let mut item_label = label;
                        while let Instruction::Label(name, next) =
                            self.tables.graph.code[inner as usize]
                        {
                            item_label = name;
                            inner = next;
                        }
                        if let Instruction::Ref(id) = self.tables.graph.code[inner as usize] {
                            let mut accepted = 0;
                            while accepted < 128 && count + accepted < max {
                                let before = state.position;
                                self.trivia(&mut state);
                                let Some(hit) =
                                    self.probe
                                        .reusable_rule(id, state.position, state.context)?
                                else {
                                    state.position = before;
                                    break;
                                };
                                if state.reopen_through.is_some_and(|target| {
                                    hit.end < target && hit.furthest >= target
                                }) {
                                    state.position = before;
                                    break;
                                }
                                if !self.language.rules[id as usize].lexical
                                    && hit.furthest > hit.end
                                {
                                    let mut checkpoint = state.clone();
                                    checkpoint.stack = self.tasks.push(
                                        Task::AfterRepeat {
                                            code,
                                            count: count + accepted,
                                            min,
                                            max,
                                            label,
                                            start: state.position,
                                            history: state.history,
                                        },
                                        state.stack,
                                    );
                                    state.prefix = Some(self.checkpoint(Prefix {
                                        state: checkpoint,
                                        id,
                                        power: 0,
                                        label: item_label,
                                        furthest: hit.furthest,
                                        reach: 0,
                                    }));
                                }
                                state.position = hit.end;
                                state.clean += 1;
                                self.event(
                                    &mut state,
                                    Event::Strict {
                                        root: hit.root,
                                        label: item_label,
                                    },
                                );
                                accepted += 1;
                            }
                            if accepted > 0 {
                                if state.prefix.is_none() && self.queue.is_empty() {
                                    self.commit(&mut state);
                                    state.skipped = 0;
                                    state.mandatory_skipped = 0;
                                    state.missing = 0;
                                    state.origin = state.position;
                                }
                                self.best = Some(state.clone());
                                self.reused_batches += 1;
                                self.push(
                                    &mut state,
                                    Task::Repeat {
                                        code,
                                        count: count + accepted,
                                        min,
                                        max,
                                        label,
                                    },
                                );
                                self.enqueue(state);
                                continue;
                            }
                        }
                    }
                    let before_trivia = state.position;
                    self.trivia(&mut state);
                    let starts = count < max && self.starts(code, state.position)?;
                    if count >= min && !starts {
                        let mut stop = state.clone();
                        stop.position = before_trivia;
                        self.enqueue(stop);
                        if state.position < self.source.len() {
                            self.delete(state, task)?;
                        }
                        continue;
                    }
                    if count >= max {
                        state.position = before_trivia;
                        self.enqueue(state);
                        continue;
                    }
                    if count >= min
                        && self
                            .strict_expr(code, state.position, state.context)?
                            .is_none()
                    {
                        let mut stop = state.clone();
                        stop.position = before_trivia;
                        self.enqueue(stop);
                    }
                    let start = state.position;
                    let history = state.history;
                    self.push(
                        &mut state,
                        Task::AfterRepeat {
                            code,
                            count,
                            min,
                            max,
                            label,
                            start,
                            history,
                        },
                    );
                    self.expr(&mut state, code, None, 0, label);
                }
                Task::AfterRepeat {
                    code,
                    count,
                    min,
                    max,
                    label,
                    start,
                    history: _,
                } => {
                    if state.position == start && max > 1 {
                        continue;
                    }
                    // A nested list cannot validate repairs made before its element.
                    // Otherwise a conjectured outer branch can discard the true
                    // continuation after recognizing an unrelated inner item.
                    if max > 1
                        && state.clean > 0
                        && ((state.cost > 0 && state.origin >= start)
                            || (state.cost == 0 && self.queue.is_empty() && state.prefix.is_none()))
                    {
                        self.commit(&mut state);
                        state.cost = 0;
                        state.skipped = 0;
                        state.mandatory_skipped = 0;
                        state.missing = 0;
                        state.origin = state.position;
                        self.best = Some(state.clone());
                    }
                    self.push(
                        &mut state,
                        Task::Repeat {
                            code,
                            count: count + 1,
                            min,
                            max,
                            label,
                        },
                    );
                }
                Task::Tail {
                    point,
                    power,
                    label,
                    start,
                } => {
                    let before_trivia = state.position;
                    self.trivia(&mut state);
                    let Instruction::Pratt { infixes, .. } =
                        self.tables.graph.code[self.tables.graph.rules[point as usize] as usize]
                    else {
                        unreachable!()
                    };
                    let mut extended = false;
                    for id in infixes {
                        let rule = &self.language.rules[*id as usize];
                        if rule.precedence < power {
                            continue;
                        }
                        let Instruction::Sequence(parts) =
                            &self.tables.graph.code[self.tables.graph.rules[*id as usize] as usize]
                        else {
                            continue;
                        };
                        let parts = parts.clone();
                        if parts.len() < 2 || !self.starts(parts[1], state.position)? {
                            continue;
                        }
                        extended = true;
                        let mut branch = state.clone();
                        let left_label = match self.tables.graph.code[parts[0] as usize] {
                            Instruction::Label(name, _) => name,
                            _ => "",
                        };
                        self.event(
                            &mut branch,
                            Event::Wrap {
                                id: *id,
                                start,
                                left_label,
                                label,
                            },
                        );
                        self.push(&mut branch, task);
                        self.push(
                            &mut branch,
                            Task::Close {
                                id: *id,
                                start,
                                label,
                            },
                        );
                        for (i, part) in parts.iter().enumerate().skip(1).rev() {
                            self.expr(
                                &mut branch,
                                *part,
                                if i + 1 == parts.len() {
                                    rule.owner
                                } else {
                                    None
                                },
                                rule.precedence
                                    .saturating_add(u32::from(!rule.right_associative)),
                                "",
                            );
                        }
                        self.enqueue(branch);
                    }
                    if extended {
                        continue;
                    }
                    state.position = before_trivia;
                }
            }
            self.enqueue(state);
        }
        Err(Diagnostic::new(
            "limit",
            [self.best.as_ref().map_or(0, |s| s.position) as u32; 2],
            "no repair within local recovery limits",
        ))
    }
    fn commit(&mut self, state: &mut State) {
        self.queue.clear();
        self.seen.clear();
        self.states.clear();
        self.epoch_states = 0;
        self.prefixes.clear();
        state.prefix = None;
        state.reopen_through = None;
        // Compact only the new selected suffix: rescanning the entire accepted
        // history at every error would make dense damage quadratic.
        let mut suffix = Vec::new();
        let mut h = state.history;
        while h > self.committed_history {
            let (previous, event) = self.history[h as usize];
            suffix.push((h, event));
            h = previous;
        }
        suffix.reverse();
        let mut roots: Vec<_> = suffix
            .iter()
            .filter_map(|(_, e)| match e {
                Event::Strict { root, .. } => Some(*root),
                _ => None,
            })
            .collect();
        self.probe.commit(&mut roots, state.position);
        let mut roots = roots.into_iter();
        self.history.truncate(self.committed_history as usize + 1);
        let mut remapped = HashMap::new();
        for (old, mut event) in suffix {
            if let Event::Strict { root, .. } = &mut event {
                *root = roots.next().unwrap();
            }
            let id = self.history.len() as u32;
            self.history.push((h, event));
            remapped.insert(old, id);
            h = id;
        }
        state.history = h;
        self.committed_history = h;
        // Only the selected continuation survives a stable list boundary.
        // Re-intern its spine so scratch states/tasks don't accumulate per byte.
        let mut spine = Vec::new();
        let mut stack = state.stack;
        while stack != 0 {
            let (task, next) = self.tasks.nodes[stack as usize];
            let task = match task {
                Task::AfterRepeat {
                    history,
                    code,
                    count,
                    min,
                    max,
                    label,
                    start,
                } => Task::AfterRepeat {
                    history: remapped.get(&history).copied().unwrap_or(history),
                    code,
                    count,
                    min,
                    max,
                    label,
                    start,
                },
                _ => task,
            };
            spine.push(task);
            stack = next;
        }
        self.tasks.nodes.truncate(1);
        self.tasks.known.clear();
        state.stack = 0;
        for task in spine.into_iter().rev() {
            state.stack = self.tasks.push(task, state.stack);
        }
        self.best = Some(state.clone());
    }
    /// Whether the tasks of `stack`, entered under parse context `context`,
    /// may continue at `at`.
    fn continuation_starts(
        &mut self,
        mut stack: u32,
        at: usize,
        mut context: u64,
    ) -> Result<bool, Diagnostic> {
        while stack != 0 {
            let (task, next) = self.tasks.nodes[stack as usize];
            match task {
                Task::End => return Ok(at == self.source.len()),
                Task::Context { value } => context = value,
                Task::Expr { code, .. } => {
                    if self.starts(code, at)? && self.strict_expr(code, at, context)?.is_some() {
                        return Ok(true);
                    }
                    if !self.nullable(code) {
                        return Ok(false);
                    }
                }
                Task::Rule { id, power, .. } => {
                    return Ok(self.probe.rule(id, at, power, context)?.is_some());
                }
                Task::Repeat {
                    code, min, count, ..
                } => {
                    if self.starts(code, at)? && self.strict_expr(code, at, context)?.is_some() {
                        return Ok(true);
                    }
                    if count < min {
                        return Ok(false);
                    }
                }
                Task::Close { .. }
                | Task::Tail { .. }
                | Task::AfterRepeat { .. }
                | Task::Assumed { .. } => {}
            }
            stack = next;
        }
        Ok(at == self.source.len())
    }
    /// Search exhaustion discards only the current incomplete list element,
    /// then resumes at a strict element or a grammar-derived outer continuation.
    /// This is an explicit, measured fallback, not a minimum-cost repair claim.
    fn resynchronize(&mut self) -> Result<bool, Diagnostic> {
        let Some(best) = self.best.clone() else {
            return Ok(false);
        };
        let mut stack = best.stack;
        // The parse context the task at `stack` runs under.
        let mut context = best.context;
        while stack != 0 {
            let (task, next) = self.tasks.nodes[stack as usize];
            if let Task::Context { value } = task {
                context = value;
            }
            if let Task::AfterRepeat {
                code,
                count,
                min,
                max,
                label,
                start,
                history,
            } = task
            {
                if max > 1 {
                    let mut at = best.position.max(start);
                    if at == start {
                        at += self.source.character(at).map_or(0, char::len_utf8);
                    }
                    let bound = self
                        .source
                        .len()
                        .min(at.saturating_add(self.options.max_local_bytes));
                    while at <= bound {
                        let mut cursor = best.clone();
                        cursor.position = at;
                        self.trivia(&mut cursor);
                        at = cursor.position;
                        if at > bound {
                            break;
                        }
                        self.stats.work += 1;
                        self.cancellation.check(self.stats.work, [at as u32; 2])?;
                        if self.stats.work.saturating_add(self.probe.work()) > self.budget() {
                            return Err(Diagnostic::new(
                                "limit",
                                [at as u32; 2],
                                "recovery work limit exceeded during resynchronization",
                            ));
                        }
                        let element = self.starts(code, at)?
                            && self.strict_expr(code, at, context)?.is_some();
                        let continuation =
                            count >= min && self.continuation_starts(next, at, context)?;
                        if at > start && at < self.source.len() && (element || continuation) {
                            let mut resumed = best.clone();
                            resumed.history = history;
                            resumed.position = at;
                            resumed.stack = next;
                            resumed.cost = 0;
                            resumed.skipped = 0;
                            resumed.mandatory_skipped = 0;
                            resumed.missing = 0;
                            resumed.clean = 0;
                            resumed.origin = at;
                            resumed.context = context;
                            self.event(&mut resumed, Event::Skip { start, end: at });
                            self.event(&mut resumed, Event::Exhausted { at: start });
                            self.push(
                                &mut resumed,
                                Task::Repeat {
                                    code,
                                    count,
                                    min,
                                    max,
                                    label,
                                },
                            );
                            self.queue.clear();
                            self.seen.clear();
                            self.epoch_states = 0;
                            self.stats.fallback_count += 1;
                            self.best = Some(resumed.clone());
                            self.enqueue(resumed);
                            return Ok(true);
                        }
                        if at == self.source.len() {
                            break;
                        }
                        let end = self.skip_end(at)?;
                        if end <= at {
                            break;
                        }
                        at = end;
                    }
                }
            }
            stack = next;
        }
        Ok(false)
    }
    fn strict_expr(
        &mut self,
        code: Code,
        at: usize,
        context: u64,
    ) -> Result<Option<()>, Diagnostic> {
        // Used to preserve ordered choice at a failure expansion. Reconstructing
        // a full expression here is unnecessary: its original static Expr is
        // retained in Grammar for strict recognition.
        self.probe
            .predicate(self.tables.graph.expressions[code as usize], at, context)
            .map(|yes| yes.then_some(()))
    }
}
impl<'g> Engine<'g, '_, StrictProbe<'g, '_>> {
    fn finish(self, state: State, failure: Option<Diagnostic>) -> RecoveredParse<'g> {
        let language = self.language;
        let source = self.source.flat();
        match self.finish_checked(state, failure) {
            Ok(parsed) => parsed,
            Err(error) => tree::fallback(language, source, error),
        }
    }
    fn finish_checked(
        mut self,
        state: State,
        failure: Option<Diagnostic>,
    ) -> Result<RecoveredParse<'g>, Diagnostic> {
        crate::cancellation::checkpoint([state.position as u32; 2])?;
        let mut work = ConstructionWork::new();
        let mut events = Vec::new();
        let mut history = state.history;
        while history > 0 {
            work.tick([state.position as u32; 2])?;
            let (previous, event) = self.history[history as usize];
            events.push(event);
            history = previous;
        }
        events.reverse();
        let mut labels = vec![""];
        let mut label_ids = HashMap::from([("", 0u16)]);
        for label in self
            .probe
            .labels()
            .iter()
            .copied()
            .chain(events.iter().flat_map(|event| match *event {
                Event::Open { label, .. } | Event::Strict { label, .. } => [label, ""],
                Event::Wrap {
                    label, left_label, ..
                } => [label, left_label],
                _ => ["", ""],
            }))
        {
            work.tick([state.position as u32; 2])?;
            if !label_ids.contains_key(label) {
                let Ok(id) = u16::try_from(labels.len()) else {
                    return Err(Diagnostic::new(
                        "limit",
                        [0, 0],
                        "too many syntax edge labels",
                    ));
                };
                label_ids.insert(label, id);
                labels.push(label);
            }
        }
        let mut builder = Builder::new(self.language, labels, label_ids);
        let mut repairs = Vec::new();
        let mut exhausted = Vec::new();
        for event in events {
            work.tick([state.position as u32; 2])?;
            match event {
                Event::Exhausted { at } => {
                    exhausted.push(Diagnostic::new("limit", [at as u32; 2], EXHAUSTED))
                }
                Event::Open { id, start, label } => builder.frames.push(Frame {
                    id,
                    start,
                    label,
                    children: vec![],
                }),
                Event::Close { end } => builder.close(end),
                Event::Strict { root, label } => {
                    builder.strict(root, label, &self.probe, &mut work)?
                }
                Event::Missing { expected, at } => repairs.push(Repair::Missing {
                    expected,
                    at: at as u32,
                }),
                Event::Skip { start, end } => repairs.push(Repair::Skipped {
                    span: [start as u32, end as u32],
                }),
                Event::Wrap {
                    id,
                    start,
                    left_label,
                    label,
                } => {
                    let child = builder
                        .frames
                        .last_mut()
                        .and_then(|f| f.children.pop())
                        .map(|mut e| {
                            e.label = builder.label_ids[left_label];
                            e
                        });
                    builder.frames.push(Frame {
                        id,
                        start,
                        label,
                        children: child.into_iter().collect(),
                    });
                }
            }
        }
        if failure.is_some() {
            self.stats.fallback_count += 1;
            if state.position < self.source.len() {
                repairs.push(Repair::Skipped {
                    span: [state.position as u32, self.source.len() as u32],
                });
            }
        }
        while builder.frames.len() > 1 {
            work.tick([state.position as u32; 2])?;
            builder.close(state.position);
        }
        let mut roots = builder.frames.pop().unwrap().children;
        let root = if roots.len() == 1 {
            roots.remove(0).node
        } else {
            let id = builder.nodes.len() as u32;
            builder.nodes.push(Node {
                rule: self.language.start,
                span: [0, self.source.len() as u32],
                first_child: builder.edges.len() as u32,
                child_count: roots.len() as u32,
            });
            builder.edges.extend(roots);
            id
        };
        builder.nodes[root as usize].span = [0, self.source.len() as u32];
        let mut diagnostics = repair_diagnostics(
            &repairs,
            self.source.flat(),
            self.language.trivia,
            &mut work,
        )?;
        diagnostics.extend(exhausted);
        if let Some(error) = failure {
            diagnostics.push(error);
        }
        if diagnostics.is_empty() {
            diagnostics.push(Diagnostic::new(
                "syntax",
                [state.position as u32; 2],
                "incomplete syntax",
            ));
        }
        let mut missing = HashSet::new();
        for repair in &repairs {
            work.tick([state.position as u32; 2])?;
            if let Repair::Missing {
                expected: Expected::Rule(rule),
                at,
            } = repair
            {
                missing.insert((*rule, *at));
            }
        }
        let mut damaged_nodes = Vec::new();
        for (id, node) in builder.nodes.iter().enumerate() {
            work.tick(node.span)?;
            if node.span[0] == node.span[1] && missing.contains(&(node.rule, node.span[0])) {
                damaged_nodes.push(id as u32);
            }
        }
        let coverage = coverage(
            self.source.flat(),
            &repairs,
            &builder.nodes,
            self.language,
            &mut work,
        )?;
        self.stats.repair_count = repairs.len() as u64;
        self.stats.work += self.probe.work();
        builder.nodes.shrink_to_fit();
        builder.edges.shrink_to_fit();
        builder.labels.shrink_to_fit();
        let parsed = RecoveredParse {
            tree: SyntaxTree {
                language: self.language,
                source: self.source.flat().into(),
                nodes: builder.nodes,
                edges: builder.edges,
                labels: builder.labels,
                root,
                recovery: Some(Box::new(RecoveryData {
                    repairs,
                    coverage,
                    diagnostics: diagnostics.clone(),
                    damaged_nodes,
                })),
            },
            diagnostics,
            stats: self.stats,
        };
        crate::cancellation::checkpoint([state.position as u32; 2])?;
        Ok(parsed)
    }
}

struct ConstructionWork {
    poll: crate::cancellation::Poll,
    work: u64,
}
impl ConstructionWork {
    fn new() -> Self {
        Self {
            poll: crate::cancellation::Poll::new(),
            work: 0,
        }
    }
    fn tick(&mut self, span: [u32; 2]) -> Result<(), Diagnostic> {
        self.work = self.work.saturating_add(1);
        self.poll.check(self.work, span)
    }
}

struct Frame<'g> {
    id: u16,
    start: usize,
    label: &'g str,
    children: Vec<Edge>,
}
struct Builder<'g> {
    language: &'g Language<'g>,
    frames: Vec<Frame<'g>>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    labels: Vec<&'g str>,
    label_ids: HashMap<&'g str, u16>,
}
impl<'g> Builder<'g> {
    fn new(
        language: &'g Language<'g>,
        labels: Vec<&'g str>,
        label_ids: HashMap<&'g str, u16>,
    ) -> Self {
        Self {
            language,
            frames: vec![Frame {
                id: language.start,
                start: 0,
                label: "",
                children: vec![],
            }],
            nodes: vec![],
            edges: vec![],
            labels,
            label_ids,
        }
    }
    fn close(&mut self, end: usize) {
        if self.frames.len() < 2 {
            return;
        }
        let frame = self.frames.pop().unwrap();
        let rule = &self.language.rules[frame.id as usize];
        if rule.alias && frame.children.is_empty() && rule.owner.is_none() {
            return;
        }
        let node = if (rule.transparent || rule.alias) && frame.children.len() == 1 {
            frame.children[0].node
        } else {
            let node = self.nodes.len() as u32;
            self.nodes.push(Node {
                rule: frame.id,
                span: [frame.start as u32, end as u32],
                first_child: self.edges.len() as u32,
                child_count: frame.children.len() as u32,
            });
            self.edges.extend(frame.children);
            node
        };
        self.frames.last_mut().unwrap().children.push(Edge {
            label: self.label_ids[frame.label],
            node,
        });
    }
    fn strict(
        &mut self,
        root: u32,
        label: &'g str,
        probe: &StrictProbe<'g, '_>,
        work: &mut ConstructionWork,
    ) -> Result<(), Diagnostic> {
        if root == u32::MAX {
            return Ok(());
        }
        let mut pending = vec![(root, false)];
        let mut mapped = HashMap::new();
        while let Some((old, visited)) = pending.pop() {
            let n = probe.nodes()[old as usize];
            work.tick(n.span)?;
            let children =
                &probe.edges()[n.first_child as usize..(n.first_child + n.child_count) as usize];
            if !visited {
                pending.push((old, true));
                for child in children.iter().rev() {
                    work.tick(n.span)?;
                    pending.push((child.node, false));
                }
            } else {
                let node = self.nodes.len() as u32;
                self.nodes.push(Node {
                    first_child: self.edges.len() as u32,
                    ..n
                });
                for edge in children {
                    work.tick(n.span)?;
                    self.edges.push(Edge {
                        label: self.label_ids[probe.label(edge)],
                        node: mapped[&edge.node],
                    });
                }
                mapped.insert(old, node);
            }
        }
        self.frames.last_mut().unwrap().children.push(Edge {
            label: self.label_ids[label],
            node: mapped[&root],
        });
        Ok(())
    }
}

fn repair_diagnostics(
    repairs: &[Repair],
    source: &str,
    policy: TriviaPolicy,
    work: &mut ConstructionWork,
) -> Result<Vec<Diagnostic>, Diagnostic> {
    let mut result: Vec<Diagnostic> = vec![];
    for repair in repairs {
        work.tick([0, source.len() as u32])?;
        let (span, message) = match repair {
            Repair::Missing { expected, at } => ([*at, *at], format!("missing {expected:?}")),
            Repair::Skipped { span } => (*span, "unexpected source".into()),
        };
        if let Some(previous) = result.last_mut() {
            if previous.span[1] <= span[0]
                && source[previous.span[1] as usize..span[0] as usize]
                    .chars()
                    .all(|c| policy.whitespace(c))
            {
                previous.span[1] = span[1];
                continue;
            }
        }
        result.push(Diagnostic::new("syntax", span, message));
    }
    Ok(result)
}

fn coverage(
    source: &str,
    repairs: &[Repair],
    nodes: &[Node],
    language: &Language,
    work: &mut ConstructionWork,
) -> Result<Vec<Coverage>, Diagnostic> {
    let mut skipped = Vec::new();
    for repair in repairs {
        work.tick([0, source.len() as u32])?;
        if let Repair::Skipped { span } = repair {
            skipped.push(*span);
        }
    }
    skipped.sort_unstable();
    let mut tokens = Vec::new();
    for node in nodes {
        work.tick(node.span)?;
        if language.rules[node.rule as usize].lexical && node.span[0] < node.span[1] {
            tokens.push(node.span);
        }
    }
    tokens.sort_unstable();
    let (mut sk, mut tk, mut at) = (0, 0, 0usize);
    let mut result: Vec<Coverage> = vec![];
    while at < source.len() {
        work.tick([at as u32; 2])?;
        while sk < skipped.len() && skipped[sk][1] as usize <= at {
            sk += 1;
        }
        while tk < tokens.len() && tokens[tk][1] as usize <= at {
            tk += 1;
        }
        let (end, kind) = if sk < skipped.len() && skipped[sk][0] as usize <= at {
            (skipped[sk][1] as usize, CoverageKind::Skipped)
        } else if tk < tokens.len() && tokens[tk][0] as usize <= at {
            (tokens[tk][1] as usize, CoverageKind::Retained)
        } else {
            let rest = &source[at..];
            if language.trivia.comments() && rest.starts_with("//") {
                (
                    at + rest.find('\n').unwrap_or(rest.len()),
                    CoverageKind::Trivia,
                )
            } else if language.trivia.comments()
                && rest.starts_with("/*")
                && rest[2..].contains("*/")
            {
                (at + rest[2..].find("*/").unwrap() + 4, CoverageKind::Trivia)
            } else {
                let c = rest.chars().next().unwrap();
                (
                    at + c.len_utf8(),
                    if language.trivia.whitespace(c) {
                        CoverageKind::Trivia
                    } else {
                        CoverageKind::Retained
                    },
                )
            }
        };
        // A skipped range always wins, even when it falls inside a lexical span.
        let end = if sk < skipped.len() && skipped[sk][0] as usize > at {
            end.min(skipped[sk][0] as usize)
        } else {
            end
        };
        if let Some(last) = result.last_mut().filter(|last| last.kind == kind) {
            last.span[1] = end as u32;
        } else {
            result.push(Coverage {
                span: [at as u32, end as u32],
                kind,
            });
        }
        at = end;
    }
    Ok(result)
}

#[test]
fn task_interning_distinguishes_labels_and_continuations() {
    let mut tasks = Tasks::new();
    let expr = |label| Task::Expr {
        code: 7,
        owner: Some(u16::MAX),
        power: u32::MAX,
        label,
        arms: true,
    };
    let first = tasks.push(expr("Left"), 0);
    let second = tasks.push(expr("Right"), 0);
    let nested = tasks.push(expr("Left"), first);
    assert_ne!(first, second);
    assert_ne!(first, nested);
    assert_eq!(tasks.push(expr("Left"), 0), first);
    assert_eq!(tasks.push(expr("Right"), 0), second);
}

#[cfg(test)]
mod cancellation_finish_tests {
    use super::*;
    #[test]
    fn flat_recovery_finishing_observes_cancellation_without_repairs() {
        let rules = [Rule {
            name: "Root",
            lexical: false,
            expr: Expr::Repeat {
                inner: &Expr::Literal("x"),
                min: 0,
                max: u32::MAX,
            },
            except: &[],
            precedence: 0,
            right_associative: false,
            transparent: false,
            alias: false,
            owner: None,
            reads: 0,
            operand_arms: false,
            action: Action::None,
        }];
        let language = Language {
            trivia: TriviaPolicy::Nitrogen,
            profile: Profile::SyntaxOnly,
            rules: &rules,
            start: 0,
            types: &[],
            operations: &[],
            handlers: &[],
            checks: &[],
            helpers: &[],
            rule_checks: &[],
            patterns: &[],
            source_hash: "finish-cancel",
        };
        let source = format!("{}?", "x ".repeat(5000));
        for after in [0, 3] {
            let mut engine = engine(
                &language,
                Source::Flat(&source),
                Limits::default(),
                RecoveryOptions::default(),
                StrictProbe::new(&language, &source, Limits::default()),
                std::sync::Arc::new(Tables::new(&language)),
            );
            let state = engine.run().unwrap();
            let calls = std::sync::atomic::AtomicUsize::new(0);
            let token = CancellationToken::from_predicate(move || {
                calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= after
            });
            let result = with_cancellation(&token, || engine.finish(state, None));
            assert!(result.diagnostics.iter().any(|d| d.category == "cancelled"));
            assert!(result.tree.recovery.as_ref().unwrap().repairs.is_empty());
        }
    }
}
