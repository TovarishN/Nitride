//! Runtime bridge for generated structural syntax bodies. Storage and rule
//! dispatch stay with Parser; callbacks never publish their own nodes.
use super::*;

/// Whether generated code matched, or that it stopped with a diagnostic.
type Flow = Result<bool, Stop>;
/// Generated code stopped. The parser holds the diagnostic, so that every
/// generated call can return its result in a register.
#[derive(Debug)]
pub struct Stop;
pub type SyntaxBody = fn(&mut SyntaxContext<'_, '_, '_>, u32, u32) -> Flow;
impl Parser<'_, '_> {
    /// Keeps `diagnostic` for the interpreted caller of generated code.
    #[cold]
    #[inline(never)]
    fn stop(&mut self, diagnostic: Diagnostic) -> Stop {
        self.stopped = Some(Box::new(diagnostic));
        Stop
    }
    /// The result of generated code, with the diagnostic it stopped with.
    #[inline]
    pub(super) fn resumed(&mut self, result: Flow) -> Result<bool, Diagnostic> {
        result.map_err(|Stop| *self.stopped.take().expect("a diagnostic for every stop"))
    }
    /// Whether generated bodies entered now may call rules directly: there is
    /// no earlier parse to reuse, no failure to record and no option that
    /// changes what a rule builds. All of these hold for a whole parse. The
    /// census counts rule calls, so it keeps the general ones.
    pub(super) fn parses_afresh(&self) -> bool {
        !cfg!(feature = "census")
            && self.optimize_recognition
            && self.reusable.is_empty()
            && self.prior_nodes.is_empty()
            && self.failure_checkpoint.is_none()
            && !self.options.alias_nodes
            && !self.options.token_children
    }
    /// Whether the rule called next may run as generated code, with none of
    /// `rule`'s bookkeeping: it would look up and record nothing. Takes the
    /// pending checkpoint when so, as `rule` would.
    #[inline(always)]
    fn calls_directly(&mut self) -> bool {
        if !self.direct
            || self.in_token != 0
            || (self.checkpoint_next && self.fact_level < FACT_LEVELS)
        {
            return false;
        }
        self.checkpoint_next = false;
        true
    }
    /// `rule` for a Pratt operand, as generated code when that is allowed.
    /// The operand's start has already been tested.
    pub(super) fn prefix_rule(
        &mut self,
        id: u16,
        power: u32,
        depth: u32,
    ) -> Result<Option<Handle>, Diagnostic> {
        let Some(rule) = self
            .compiled
            .and_then(|p| p.rules.get(id as usize).copied().flatten())
            .filter(|_| self.calls_directly())
        else {
            return self.rule(id, power, depth);
        };
        self.tick(depth)?;
        let mark = self.mark();
        self.trivia()?;
        let mut children = self.edge_buffers.pop().unwrap_or_default();
        children.reset(self.position, None);
        let matched = rule(
            &mut SyntaxContext::new(self, &mut children),
            power,
            depth - 1,
        );
        let matched = self.resumed(matched)?;
        let node = matched.then(|| children.first_node().unwrap_or(NO_NODE));
        Self::recycle(&mut self.edge_buffers, children);
        if !matched {
            self.restore(mark);
        }
        Ok(node)
    }
}
impl Parser<'_, '_> {
    /// Whether a word that ends before `at` would go on there.
    fn word_continues(&mut self, at: usize) -> bool {
        self.source
            .character(at)
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    }
}
/// The value of a runtime result, or a return that stops generated code.
macro_rules! run {
    ($parser:expr, $result:expr) => {
        match $result {
            Ok(value) => value,
            Err(diagnostic) => return Err($parser.stop(diagnostic)),
        }
    };
}
/// Generated callbacks paired with their unchanged language/lexical table.
pub struct CompiledParser {
    pub(crate) lexers: &'static crate::lexical::CompiledLexers,
    pub(crate) bodies: &'static [Option<SyntaxBody>],
    pub(crate) tails: &'static [Option<SyntaxBody>],
    /// Whole calls of the rules with bodies, after trivia and the start test.
    pub(crate) rules: &'static [Option<SyntaxBody>],
}
impl CompiledParser {
    pub const fn new(
        lexers: &'static crate::lexical::CompiledLexers,
        bodies: &'static [Option<SyntaxBody>],
        tails: &'static [Option<SyntaxBody>],
        rules: &'static [Option<SyntaxBody>],
    ) -> Self {
        Self {
            lexers,
            bodies,
            tails,
            rules,
        }
    }
}
/// A mark belongs to the parser/context that created it.
#[derive(Clone, Copy)]
pub struct SyntaxMark {
    mark: Mark,
    len: usize,
    last_end: u32,
    checkpoint: bool,
    /// The enclosing census reach, while a census measures the iteration's.
    census_reach: Option<usize>,
}
/// A lookahead test under way; as for `SyntaxMark`.
pub struct SyntaxTest {
    mark: Mark,
    furthest: usize,
    len: usize,
    last_end: u32,
    census_reach: Option<usize>,
}
/// Borrowed access to the current parser and child buffer. This is a concrete
/// context so generated primitive calls can inline without virtual dispatch.
pub struct SyntaxContext<'p, 's, 'g> {
    parser: &'p mut Parser<'s, 'g>,
    children: &'p mut Children,
}
impl<'p, 's, 'g> SyntaxContext<'p, 's, 'g> {
    pub(super) fn new(parser: &'p mut Parser<'s, 'g>, children: &'p mut Children) -> Self {
        Self { parser, children }
    }
    /// Check the generated function's actual stack frame without charging an
    /// additional logical expression. Recursive rule calls retain their checks.
    #[inline]
    pub fn guard(&mut self) -> Result<(), Stop> {
        let parser = &mut *self.parser;
        if super::super::stack_position_inline().abs_diff(parser.stack_base) > parser.stack_budget {
            return Err(parser.stop(Diagnostic::new(
                "limit",
                [parser.position as u32; 2],
                super::super::STACK_EXHAUSTED,
            )));
        }
        Ok(())
    }
    /// Charges `steps` nested expressions entered at this position, the
    /// deepest at `depth`.
    #[inline(always)]
    pub fn charge(&mut self, steps: u64, depth: u32) -> Result<(), Stop> {
        run!(self.parser, self.parser.charge(steps, depth));
        Ok(())
    }
    #[inline]
    pub fn finish(&mut self, matched: bool) -> bool {
        if !matched {
            self.parser.furthest = self.parser.furthest.max(self.parser.position);
        }
        matched
    }
    /// A literal, which needs a word boundary after it when `KEYWORD`.
    #[inline(always)]
    pub fn literal<const N: usize, const KEYWORD: bool>(
        &mut self,
        text: &'static [u8; N],
    ) -> Result<bool, Stop> {
        run!(self.parser, self.parser.trivia());
        let parser = &mut *self.parser;
        let at = parser.position;
        let end = at + N;
        let matched = if let Some(source) = parser.source.contiguous_text() {
            let source = source.as_bytes();
            let read = end + usize::from(KEYWORD);
            parser.source.observe(read.min(source.len() + 1) as u64);
            source.get(at..end).is_some_and(|read| read == text)
                && (!KEYWORD
                    || match source.get(end) {
                        Some(byte) if !byte.is_ascii() => !parser.word_continues(end),
                        next => !next.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_'),
                    })
        } else {
            let text = std::str::from_utf8(text).expect("a literal's text");
            parser.source.matches(at, text) && !(KEYWORD && parser.word_continues(end))
        };
        if matched {
            parser.position = end;
            parser.census_consumed();
        } else {
            parser.furthest = parser.furthest.max(at);
        }
        Ok(matched)
    }
    /// `context(Flag)`: whether the flag with bit index `flag` is set.
    #[inline]
    pub fn context(&self, flag: u8) -> bool {
        self.parser.context & (1 << flag) != 0
    }
    /// `scan(B)`: whether scan finder `find` reports an end from the cursor.
    /// Its reads count as the enclosing rule's.
    #[inline]
    pub fn scan(&mut self, find: crate::boundary::ScanFinder) -> bool {
        let at = self.parser.position;
        find(
            &crate::syntax::text::Tracked::new(&mut self.parser.source),
            at,
        )
        .is_some()
    }
    /// Enters `with(Flag = value)`; returns the context to restore.
    #[inline]
    pub fn enter_scope(&mut self, flag: u8, value: bool) -> u64 {
        let saved = self.parser.context;
        if value {
            self.parser.context |= 1 << flag;
        } else {
            self.parser.context &= !(1 << flag);
        }
        saved
    }
    /// Leaves a scope entered by `enter_scope`.
    #[inline]
    pub fn leave_scope(&mut self, saved: u64) {
        self.parser.context = saved;
    }
    /// A reference to a rule without generated code, or the general path of
    /// one with it.
    pub fn call(&mut self, id: u16, minimum: u32, depth: u32) -> Result<bool, Stop> {
        run!(self.parser, self.parser.trivia());
        self.call_here(id, minimum, depth)
    }
    /// `call` after its trivia.
    #[inline(never)]
    fn call_here(&mut self, id: u16, minimum: u32, depth: u32) -> Result<bool, Stop> {
        let node = run!(self.parser, self.parser.rule(id, minimum, depth + 1));
        Ok(self.attach(node))
    }
    /// Adds a called rule's node, if it built one, to the children.
    #[inline]
    fn attach(&mut self, node: Option<Handle>) -> bool {
        match node {
            Some(node) if node != NO_NODE => {
                self.children.push(
                    Edge { label: 0, node },
                    self.parser
                        .reusable
                        .previous_position(node.start + node.width),
                );
                true
            }
            Some(_) => true,
            None => self.finish(false),
        }
    }
    /// Whether a rule with start set `start` can match here. A rejection
    /// fails where the rule's first step would.
    #[inline(always)]
    fn begins(&mut self, start: RuleStart) -> bool {
        let character = self.parser.source.character(self.parser.position);
        let begins = start.allows(character);
        self.finish(begins)
    }
    /// A reference to a rule with generated code, whose whole call `rule` is.
    #[inline(always)]
    pub fn reference(
        &mut self,
        id: u16,
        start: RuleStart,
        minimum: u32,
        depth: u32,
        rule: impl Fn(&mut Self, u32, u32) -> Result<bool, Stop>,
    ) -> Result<bool, Stop> {
        run!(self.parser, self.parser.trivia());
        if !self.parser.calls_directly() {
            return self.call_here(id, minimum, depth);
        }
        // The call's entry, and the trivia it looks for again.
        self.charge(2, depth + 1)?;
        if !self.begins(start) {
            return Ok(false);
        }
        rule(self, minimum, depth)
    }
    /// A reference to a lexical rule.
    #[inline(always)]
    pub fn token(&mut self, id: u16, start: RuleStart, depth: u32) -> Result<bool, Stop> {
        run!(self.parser, self.parser.trivia());
        if !self.parser.calls_directly() {
            return self.call_here(id, 0, depth);
        }
        if !self.begins(start) {
            self.charge(1, depth + 1)?;
            return Ok(false);
        }
        self.token_here(id, depth)
    }
    #[inline(never)]
    fn token_here(&mut self, id: u16, depth: u32) -> Result<bool, Stop> {
        let node = run!(self.parser, self.parser.token_rule(id, 0, depth + 1));
        Ok(self.attach(node))
    }
    /// A reference to an extensible point.
    #[inline(always)]
    pub fn point(
        &mut self,
        id: u16,
        start: RuleStart,
        minimum: u32,
        depth: u32,
    ) -> Result<bool, Stop> {
        run!(self.parser, self.parser.trivia());
        if !self.parser.calls_directly() {
            return self.call_here(id, minimum, depth);
        }
        self.charge(2, depth + 1)?;
        if !self.begins(start) {
            return Ok(false);
        }
        self.point_here(id, minimum, depth)
    }
    #[inline(never)]
    fn point_here(&mut self, id: u16, minimum: u32, depth: u32) -> Result<bool, Stop> {
        let parser = &mut *self.parser;
        let Expr::Pratt {
            prefixes,
            infixes,
            memoize,
        } = parser.language.rules[id as usize].expr
        else {
            unreachable!("generated reference to a point that is not one")
        };
        let node = if memoize {
            parser.pratt(id, prefixes, infixes, minimum, depth + 2)
        } else {
            parser.pratt_uncached(id, prefixes, infixes, minimum, depth + 2)
        };
        let node = run!(self.parser, node);
        Ok(self.attach(node))
    }
    /// The call of a rule with a generated `body`, after its entry charges,
    /// trivia and start test: what `match_contents` does for such a rule when
    /// nothing is reused, but collecting its children in the caller's buffer.
    /// `ALIAS` and `OWNER` say whether the rule is an alias and an extensible
    /// alternative; `EXCEPT`, whether it excludes some texts.
    #[inline(always)]
    pub fn enter<const ALIAS: bool, const OWNER: bool, const EXCEPT: bool>(
        &mut self,
        id: u16,
        minimum: u32,
        depth: u32,
        body: impl Fn(&mut Self, u32, u32) -> Result<bool, Stop>,
    ) -> Result<bool, Stop> {
        let mark = self.parser.mark();
        let start = mark.position;
        self.parser.stats.native_syntax_calls += 1;
        let segment = self.children.open(start, ALIAS);
        let mut matched = body(self, minimum, depth + 2)?;
        let parser = &mut *self.parser;
        if EXCEPT && matched {
            let length = parser.position - start;
            matched = !parser.language.rules[id as usize]
                .except
                .iter()
                .any(|text| text.len() == length && parser.source.matches(start, text));
        }
        if !matched {
            parser.furthest = parser.furthest.max(parser.position);
            self.children.close(&segment);
            parser.restore(mark);
            return Ok(false);
        }
        let children = self.children.collected(&segment);
        if ALIAS {
            match children {
                // The one child stands in, labeled by this reference.
                [child] => {
                    child.label = 0;
                    parser.arena.commit(mark.trail, child.node);
                    return Ok(true);
                }
                [] if !OWNER => return Ok(true),
                // The alias's own node measures its children from its start.
                [first, ..] => first.extent -= start as u32 - segment.last_end,
                [] => {}
            }
        }
        let width = (parser.position - start) as u32;
        let node = run!(
            parser,
            parser
                .arena
                .add_committed(mark.trail, id, width, children.iter().copied(), None, None)
        );
        self.children.close(&segment);
        let node = Handle {
            node,
            start: start as u32,
            width,
        };
        self.children.push(Edge { label: 0, node }, None);
        Ok(true)
    }
    #[inline]
    pub fn children_len(&self) -> usize {
        self.children.len()
    }
    /// Labels the children from `from` on. `index` identifies `label` among
    /// the generated parser's labels.
    #[inline]
    pub fn label(
        &mut self,
        index: usize,
        label: &'g str,
        from: usize,
        depth: u32,
    ) -> Result<(), Stop> {
        let count = self.children.len() - from;
        if count != 0 {
            let id = match self.parser.label_slots.get(index) {
                Some(&id) if id != 0 => id,
                _ => self.intern(index, label)?,
            };
            self.charge(count as u64 + 1, depth)?;
            self.children.label(from, id);
        }
        Ok(())
    }
    #[cold]
    fn intern(&mut self, index: usize, label: &'g str) -> Result<u16, Stop> {
        let parser = &mut *self.parser;
        let id = run!(parser, parser.intern(label));
        if index >= parser.label_slots.len() {
            parser.label_slots.resize(index + 1, 0);
        }
        parser.label_slots[index] = id;
        Ok(id)
    }
    #[inline]
    pub fn begin_iteration(&mut self, checkpoint: bool) -> SyntaxMark {
        let mark = SyntaxMark {
            mark: self.parser.mark(),
            len: self.children.len(),
            last_end: self.children.last_end(),
            checkpoint: self.parser.checkpoint_next,
            census_reach: super::census::active().then(|| self.parser.census_reach_begin()),
        };
        if checkpoint {
            self.parser.checkpoint_next = true;
        }
        mark
    }
    #[inline]
    pub fn end_iteration(
        &mut self,
        mark: SyntaxMark,
        result: Result<bool, Stop>,
        require_progress: bool,
    ) -> Result<bool, Stop> {
        self.parser.checkpoint_next = mark.checkpoint;
        let consumed = mark
            .census_reach
            .map(|saved| self.parser.census_reach_end(saved, mark.mark.position));
        if !result? {
            if let Some(consumed) = consumed {
                super::census::repeat_exit(consumed);
            }
            self.parser.restore(mark.mark);
            self.children.rewind(mark.len, mark.last_end);
            return Ok(false);
        }
        if require_progress && self.parser.position == mark.mark.position {
            let at = [self.parser.position as u32; 2];
            return Err(self
                .parser
                .stop(Diagnostic::new("grammar", at, "zero-width repetition")));
        }
        Ok(true)
    }
    /// Starts `&x` or `!x`, which `end_test` ends.
    #[inline]
    pub fn begin_test(&mut self) -> SyntaxTest {
        super::census::predicate();
        SyntaxTest {
            mark: self.parser.mark(),
            furthest: self.parser.furthest,
            len: self.children.len(),
            last_end: self.children.last_end(),
            census_reach: super::census::active().then(|| self.parser.census_reach_begin()),
        }
    }
    /// Ends a test whose inner expression gave `result`: whether that is the
    /// `expected` one. The test moves nothing and leaves nothing behind.
    #[inline]
    pub fn end_test(
        &mut self,
        test: SyntaxTest,
        result: Result<bool, Stop>,
        expected: bool,
    ) -> Result<bool, Stop> {
        if let Some(reach) = test.census_reach {
            self.parser.census_reach_discard(reach);
        }
        self.parser.restore(test.mark);
        self.parser.furthest = test.furthest;
        self.children.rewind(test.len, test.last_end);
        let matched = result? == expected;
        Ok(self.finish(matched))
    }
    /// An ordered choice whose alternatives are generated: `alternative`
    /// attempts alternative `index` of `expr`, which must be a choice. The
    /// parser selects candidates as it does for interpreted choices.
    #[inline]
    pub fn choice(
        &mut self,
        expr: &'g Expr<'g>,
        depth: u32,
        mut alternative: impl FnMut(&mut SyntaxContext<'_, '_, '_>, usize) -> Result<bool, Stop>,
    ) -> Result<bool, Stop> {
        let Self { parser, children } = self;
        let Expr::Choice(parts) = expr else {
            return Err(parser.stop(Diagnostic::new(
                "grammar",
                [0, 0],
                "generated choice is not a choice",
            )));
        };
        let result = parser.choice(
            expr,
            parts,
            false,
            depth,
            children,
            |parser, children, index| {
                let matched = alternative(&mut SyntaxContext::new(parser, children), index);
                parser.resumed(matched)
            },
        );
        Ok(run!(parser, result))
    }
    #[inline]
    pub fn interpret(
        &mut self,
        expr: &'g Expr<'g>,
        owner: Option<u16>,
        minimum: u32,
        depth: u32,
    ) -> Result<bool, Stop> {
        let result = self
            .parser
            .expression(expr, false, owner, minimum, depth, self.children);
        Ok(run!(self.parser, result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    static LANGUAGE: Language = Language {
        trivia: crate::TriviaPolicy::Nitrogen,
        profile: Profile::SyntaxOnly,
        start: 0,
        types: &[],
        operations: &[],
        handlers: &[],
        checks: &[],
        helpers: &[],
        rule_checks: &[],
        patterns: &[],
        source_hash: "syntax-context-test",
        rules: &[Rule {
            name: "Item",
            lexical: false,
            expr: Expr::Literal("x"),
            except: &[],
            precedence: 0,
            right_associative: false,
            transparent: false,
            alias: false,
            owner: None,
            reads: 0,
            operand_arms: false,
            action: Action::None,
        }],
    };
    fn parser<'a>(text: &'a SourceText, source: &'a str) -> Parser<'a, 'static> {
        parser_of(&LANGUAGE, text, source)
    }
    fn parser_of<'a>(
        language: &'static Language<'static>,
        text: &'a SourceText,
        source: &'a str,
    ) -> Parser<'a, 'static> {
        Parser::new(
            language,
            Input {
                tables: None,
                compiled: None,
                lexers: None,
                text,
                contiguous: Some(source),
            },
            Limits::default(),
            ParseOptions::default(),
            1024 * 1024,
            None,
            Index::default(),
        )
    }
    #[test]
    fn repeat_rollback_restores_children_and_checkpoint_but_retains_reads_and_work() {
        let text = SourceText::new("x;").unwrap();
        let mut p = parser(&text, "x;");
        p.checkpoint_next = false;
        let mut out = Children::new(0, None);
        let mut c = SyntaxContext::new(&mut p, &mut out);
        let mark = c.begin_iteration(true);
        assert!(c.parser.checkpoint_next);
        assert!(c.call(0, 0, 1).unwrap());
        assert_eq!(c.children_len(), 1);
        assert!(!c.literal::<4, true>(b"long").unwrap());
        let before = c.parser.work;
        c.label(3, "value", 0, 1).unwrap();
        assert_eq!(c.parser.work, before + 2);
        let label = c.children.iter().next().unwrap().label;
        assert_eq!(c.parser.labels[label as usize], "value");
        c.finish(false);
        let work = c.parser.work;
        assert!(!c.end_iteration(mark, Ok(false), true).unwrap());
        assert_eq!(c.parser.position, 0);
        assert_eq!(c.children_len(), 0);
        assert!(!c.parser.checkpoint_next);
        assert_eq!(c.parser.source.observed(), 3);
        assert_eq!(c.parser.work, work);
        assert_eq!(c.parser.furthest, 1);
        let mark = c.begin_iteration(true);
        let error = Diagnostic::new("grammar", [0, 0], "inner failure");
        let stop = c.parser.stop(error.clone());
        let stopped = c.end_iteration(mark, Err(stop), true);
        assert_eq!(c.parser.resumed(stopped), Err(error));
        assert!(!c.parser.checkpoint_next);
        let mark = c.begin_iteration(true);
        let stopped = c.end_iteration(mark, Ok(true), true);
        assert_eq!(
            c.parser.resumed(stopped).unwrap_err().message,
            "zero-width repetition"
        );
        assert!(!c.parser.checkpoint_next);
    }
    #[test]
    fn entered_rules_measure_children_from_their_own_start() {
        let pair = |c: &mut SyntaxContext<'_, '_, '_>, _: u32, d: u32| {
            Ok(c.call(0, 0, d)? && c.call(0, 0, d)?)
        };
        let source = "x  x x";
        let text = SourceText::new(source).unwrap();
        // An alias that yields several children builds a node like any rule.
        for alias in [false, true] {
            let mut p = parser(&text, source);
            p.direct = true;
            let mut out = Children::new(0, None);
            let mut c = SyntaxContext::new(&mut p, &mut out);
            assert!(c.call(0, 0, 0).unwrap());
            c.parser.trivia().unwrap();
            assert!(if alias {
                c.enter::<true, false, false>(0, 0, 0, pair).unwrap()
            } else {
                c.enter::<false, false, false>(0, 0, 0, pair).unwrap()
            });
            let children: Vec<_> = out.iter().collect();
            assert_eq!(children.len(), 2, "alias: {alias}");
            assert_eq!([children[0].extent, children[1].extent], [1, 5]);
            let nested: Vec<_> = p.arena.children(children[1].node).collect();
            assert_eq!([nested[0].extent, nested[1].extent], [1, 2]);
        }
    }
    #[test]
    fn entered_aliases_leave_their_one_child_and_failures_leave_none() {
        let source = " x x";
        let text = SourceText::new(source).unwrap();
        let mut p = parser(&text, source);
        let mut out = Children::new(0, None);
        let mut c = SyntaxContext::new(&mut p, &mut out);
        let one = |c: &mut SyntaxContext<'_, '_, '_>, _: u32, d: u32| c.call(0, 0, d);
        let three = |c: &mut SyntaxContext<'_, '_, '_>, _: u32, d: u32| {
            Ok(c.call(0, 0, d)? && c.call(0, 0, d)? && c.call(0, 0, d)?)
        };
        c.parser.trivia().unwrap();
        for failed in [
            c.enter::<true, false, false>(0, 0, 0, three).unwrap(),
            c.enter::<false, false, false>(0, 0, 0, three).unwrap(),
        ] {
            assert!(!failed);
            assert_eq!((c.parser.position, c.children_len()), (1, 0));
        }
        assert!(c.enter::<true, false, false>(0, 0, 0, one).unwrap());
        assert_eq!((c.parser.position, c.children_len()), (2, 1));
        assert!(c.call(0, 0, 0).unwrap());
        let extents: Vec<_> = out.iter().map(|child| child.extent).collect();
        assert_eq!(extents, [2, 2]);
        assert_eq!(p.arena.mark(), 2);
    }
    #[test]
    fn lookahead_tests_leave_only_their_reads_and_work() {
        let source = "x xyz";
        let text = SourceText::new(source).unwrap();
        for (expected, found) in [(true, true), (true, false), (false, true), (false, false)] {
            let mut p = parser(&text, source);
            let mut out = Children::new(0, None);
            let mut c = SyntaxContext::new(&mut p, &mut out);
            assert!(c.call(0, 0, 0).unwrap());
            let (nodes, work) = (c.parser.arena.mark(), c.parser.work);
            let test = c.begin_test();
            // Adds a child and moves on, then fails.
            assert!(c.literal::<1, false>(b"x").unwrap());
            c.parser.position = 0;
            assert!(c.call(0, 0, 0).unwrap());
            assert!(!c.literal::<2, false>(b"yz").unwrap());
            assert_eq!((c.parser.furthest, c.children_len()), (2, 2));
            let result = Ok(found);
            let matched = c.end_test(test, result, expected).unwrap();
            assert_eq!(matched, expected == found);
            assert_eq!((c.parser.position, c.children_len()), (1, 1));
            // A failed test fails at its own position, not where it read to.
            assert_eq!(c.parser.furthest, usize::from(!matched));
            assert_eq!(c.parser.arena.mark(), nodes);
            assert!(c.parser.work > work);
            assert!(c.parser.source.observed() > 3);
        }
        let mut p = parser(&text, source);
        let mut out = Children::new(0, None);
        let mut c = SyntaxContext::new(&mut p, &mut out);
        let test = c.begin_test();
        let error = Diagnostic::new("limit", [0, 0], "inside");
        let stop = c.parser.stop(error.clone());
        let stopped = c.end_test(test, Err(stop), false);
        assert_eq!(c.parser.resumed(stopped), Err(error));
    }
    #[test]
    fn forks_decide_operands_as_their_leads_do() {
        const WORD: Expr = Expr::Ref(1);
        const A: Expr = Expr::Literal("a");
        let bodies: Vec<(bool, Expr<'static>)> = vec![
            (
                false,
                Expr::Pratt {
                    prefixes: &[2, 3, 4, 5, 6, 7, 8, 9, 10],
                    infixes: &[],
                    memoize: false,
                },
            ),
            (
                true,
                Expr::Repeat {
                    inner: &Expr::Class(&[('a', 'z'), ('é', 'é')]),
                    min: 1,
                    max: u32::MAX,
                },
            ),
            (false, A),
            (false, Expr::Sequence(&[A, Expr::Literal("x"), A])),
            (false, Expr::Sequence(&[A, Expr::Literal("y")])),
            (false, Expr::Literal("ab")),
            (false, Expr::Sequence(&[WORD, Expr::Literal("=>")])),
            (
                false,
                Expr::Choice(&[
                    Expr::Sequence(&[WORD, Expr::Literal("=>")]),
                    Expr::Sequence(&[A, WORD]),
                    Expr::Literal("("),
                ]),
            ),
            (false, Expr::Sequence(&[Expr::Any, A])),
            (false, Expr::Sequence(&[Expr::Literal("é"), WORD])),
            (false, Expr::Sequence(&[Expr::Literal("("), WORD])),
        ];
        let rules: Vec<_> = bodies
            .into_iter()
            .map(|(lexical, expr)| Rule {
                name: "Test",
                lexical,
                expr,
                action: Action::None,
                ..LANGUAGE.rules[0]
            })
            .collect();
        let language: &'static Language<'static> = Box::leak(Box::new(Language {
            rules: Box::leak(rules.into_boxed_slice()),
            ..LANGUAGE
        }));
        let mut decisions = std::collections::HashSet::new();
        for source in [
            "a", "a x", "a x a", "a  y", "a b", "ab", "ab => a", "a => a", "a/*c*/=>", "b", "b =>",
            "é", "é =>", "é a", "(", "( a", "(1", "1", "", " a x",
        ] {
            let text = SourceText::new(source).unwrap();
            let decide = |forked: bool| {
                let mut p = parser_of(language, &text, source);
                let dispatch = LocalArc::clone(&p.dispatch);
                let plan = dispatch.pratt(0).unwrap();
                let (at, character) = p.dispatch_peek(true).unwrap();
                p.furthest = 0;
                let mut peek = Peek::new(at, character);
                let accepted: Vec<usize> = if forked {
                    let fork = plan.fork(character, &dispatch)?;
                    let accepted = p.fork_accepts(fork, &mut peek, 1);
                    fork.indexes(accepted).collect()
                } else {
                    plan.prefix_candidates(character)
                        .filter(|&index| {
                            let Some(lead) = dispatch.lead(plan.prefixes[index].id) else {
                                return true;
                            };
                            let failure = p.lead_rejects(lead, &mut peek, 1);
                            p.furthest = p.furthest.max(failure.unwrap_or(0));
                            failure.is_none()
                        })
                        .collect()
                };
                Some((accepted, p.furthest, p.position))
            };
            if let Some(forked) = decide(true) {
                assert_eq!(Some(&forked), decide(false).as_ref(), "{source:?}");
                decisions.insert(forked.0);
            }
        }
        assert!(decisions.len() >= 6, "{decisions:?}");
    }
    #[test]
    fn native_callback_guard_checks_stack_without_charging_logical_work() {
        let text = SourceText::new("").unwrap();
        let mut p = parser(&text, "");
        p.stack_base = 0;
        p.stack_budget = 0;
        let mut out = Children::new(0, None);
        let mut c = SyntaxContext::new(&mut p, &mut out);
        let stopped = c.guard().map(|()| true);
        assert_eq!(c.parser.resumed(stopped).unwrap_err().category, "limit");
        assert_eq!(c.parser.work, 0);
    }
    #[test]
    fn native_trivia_skips_impossible_comments_without_changing_reads_or_work() {
        static LEXERS: crate::lexical::CompiledLexers =
            crate::lexical::CompiledLexers::new(&LANGUAGE, &[None]);
        static COMPILED: CompiledParser = CompiledParser::new(&LEXERS, &[None], &[None], &[None]);
        for source in [
            "identifier",
            "é",
            "😀",
            "",
            " \t\r\nx",
            "// line\nx",
            "/* block */x",
            "/",
            "/*",
        ] {
            let text = SourceText::new(source).unwrap();
            let mut old = parser(&text, source);
            let mut new = parser(&text, source);
            old.options.strict_comments = true;
            new.options.strict_comments = true;
            new.compiled = Some(&COMPILED);
            assert_eq!(old.trivia(), new.trivia(), "{source:?}");
            assert_eq!(
                (old.position, old.work, old.max_depth, old.source.observed()),
                (new.position, new.work, new.max_depth, new.source.observed()),
                "{source:?}"
            );
            if !matches!(source, "/" | "/*") {
                assert!(new.stats.trivia_fast_skips > 0, "{source:?}");
            }
        }
    }
}
