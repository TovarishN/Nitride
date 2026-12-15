//! Rule recognition, memo reuse and syntax construction.
use super::*;

impl<'a, 'g> Parser<'a, 'g> {
    /// Convert a failed cold strict attempt into recovery seed facts. Fact
    /// roots become owners; all other syntax, including the partial root, is
    /// reclaimed before compaction.
    pub(super) fn into_seed(mut self) -> Result<Seed<'a, 'g>, Diagnostic> {
        self.clear_memo(0);
        self.clear_memo(1);
        let generated = self
            .lexers
            .zip(self.source.contiguous_text())
            .map(|(lexers, source)| Generated {
                compiled: self.compiled,
                lexers,
                source,
            });
        let facts = std::mem::take(&mut self.facts).into_entries();
        for (.., hit) in &facts {
            if hit.root != SubtreeId::NONE {
                self.arena.retain(hit.root);
            }
            self.arena.release_cache(hit.root);
        }
        self.arena.restore(0);
        let mut arena = self.arena.finish();
        arena.labels = self.labels.into();
        let mut roots: Vec<_> = facts
            .iter()
            .map(|(.., hit)| hit.root)
            .filter(|&root| root != SubtreeId::NONE)
            .collect();
        let (arena, mapping) = arena.compact(&mut roots)?;
        let recognitions =
            Index::from_entries(facts.into_iter().filter_map(|(at, key, mut hit)| {
                if hit.root != SubtreeId::NONE {
                    hit.root = mapping.get(hit.root)?;
                }
                Some((at, key, hit))
            }));
        Ok(Seed {
            tables: self.tables.clone(),
            arena,
            recognitions,
            dispatch: std::sync::Arc::clone(&self.dispatch),
            generated,
        })
    }
    /// Reuse a cold seed for the same text: its facts need no edit mapping.
    pub(super) fn adopt_seed(&mut self, text: &'a SourceText, seed: &Seed<'a, 'g>) {
        if let Some(generated) = seed.generated {
            self.source = Reader::contiguous(text, generated.source);
        }
        self.labels = seed.arena.labels.to_vec();
        self.label_ids = label_ids(&self.labels);
        self.label_slots.clear();
        self.arena = ArenaBuilder::from_published(&seed.arena);
        self.reusable = seed.recognitions.clone();
        self.index = seed.recognitions.clone();
        self.dispatch = LocalArc::new(seed.dispatch.clone());
    }
    pub(super) fn key_minimum(&self, rule: u16, minimum: u32) -> u32 {
        if self
            .minimum_sensitive
            .get(rule as usize)
            .copied()
            .unwrap_or(true)
        {
            minimum
        } else {
            0
        }
    }

    pub(super) fn mark(&self) -> Mark {
        Mark {
            position: self.position,
            trail: self.arena.mark(),
        }
    }
    pub(super) fn restore(&mut self, mark: Mark) {
        self.position = mark.position;
        self.arena.restore(mark.trail);
        self.enforce_cache_budget();
    }
    pub(super) fn clear_memo(&mut self, generation: usize) {
        for entry in std::mem::take(&mut self.memo[generation]).into_values() {
            if let Memo::Hit { root, .. } = entry {
                self.arena.release_cache(root.node);
            }
        }
        self.memo_cost[generation] = 0;
    }
    /// Retire the older generation for a new one. Its buckets are kept: the
    /// new generation refills to the same bounded size.
    pub(super) fn rotate_memo(&mut self) {
        self.memo.swap(0, 1);
        self.memo_cost.swap(0, 1);
        for (_, entry) in self.memo[0].drain() {
            if let Memo::Hit { root, .. } = entry {
                self.arena.release_cache(root.node);
            }
        }
        self.memo_cost[0] = 0;
    }
    #[inline]
    pub(super) fn memo_storage_bound(&self) -> u64 {
        self.memo
            .iter()
            .map(|m| {
                if m.capacity() == 0 {
                    0
                } else {
                    (m.capacity() * std::mem::size_of::<(MemoKey, Memo)>() * 2 + 64) as u64
                }
            })
            .sum::<u64>()
            + self.prior_paths_bytes as u64
            + if self.prior_paths.capacity() == 0 {
                0
            } else {
                (self.prior_paths.capacity()
                    * 2
                    * (std::mem::size_of::<((SubtreeId, u32), PriorPath)>() + 1)
                    + 64) as u64
            }
    }
    /// Runs after every backtrack; the bound check is the common case.
    #[inline]
    pub(super) fn enforce_cache_budget(&mut self) {
        if self.arena.cache_only_bytes() + self.memo_storage_bound() > self.cache_budget {
            self.evict_caches();
        }
    }
    #[cold]
    #[inline(never)]
    pub(super) fn evict_caches(&mut self) {
        let budget = self.cache_budget;
        self.stats.cache_evictions += 1;
        self.clear_memo(1);
        self.clear_memo(0);
        self.prior_paths.clear();
        self.prior_paths.shrink_to_fit();
        self.prior_paths_bytes = 0;
        let mut remaining = self.pending_order.len();
        // Evict to a low-water mark: stopping just under the budget leaves no
        // room for the memo, so the next insert would clear it again.
        let target = budget - budget / 4;
        while self.arena.cache_only_bytes() > target && remaining != 0 {
            let Some(key) = self.pending_order.pop_back() else {
                break;
            };
            let Some(hit) = self.facts.get(&key).copied() else {
                remaining -= 1;
                continue;
            };
            if hit.root != SubtreeId::NONE && !self.arena.is_cache_only(hit.root) {
                // Its active/history owner already keeps the syntax alive.
                // Deleting this fact cannot relieve graph pressure, but loses
                // useful recognition for the first edit of a cold snapshot.
                self.pending_order.push_front(key);
                remaining -= 1;
                continue;
            }
            self.facts.remove(&key);
            self.pending_failures -= usize::from(hit.root == SubtreeId::NONE);
            self.arena.release_cache(hit.root);
            // Releasing a cached parent may expose previously owned children.
            remaining = self.pending_order.len();
        }
        self.arena.trim_dead_ids();
        debug_assert!(self.arena.cache_only_bytes() + self.memo_storage_bound() <= budget);
    }
    #[allow(clippy::vec_box)] // See `Parser::edge_buffers`.
    pub(super) fn recycle(pool: &mut Vec<Box<Children>>, mut buffer: Box<Children>) {
        if buffer.allocated() {
            buffer.clear();
            pool.push(buffer);
        }
    }
    pub(super) fn find_prior(
        &mut self,
        rule: u16,
        start: u32,
    ) -> Result<Option<PriorNode>, Diagnostic> {
        // Without prior nodes there is no scope to search: a cold parse.
        if self.prior_nodes.is_empty() {
            return Ok(None);
        }
        let approximate = self.reusable.construction_position(start).unwrap_or(start);
        let mut scope = None;
        for i in (0..self.prior_nodes.len()).rev() {
            let prior = self.prior_nodes[i];
            let Some(node) = self.arena.node(prior.node) else {
                continue;
            };
            if node.rule == rule && (prior.start == start || prior.old_start == approximate) {
                return Ok(Some(PriorNode { start, ..prior }));
            }
            if scope.is_none()
                && (prior.start == start
                    || (prior.old_start <= approximate
                        && approximate <= prior.old_start + node.width))
            {
                scope = Some(prior);
            }
        }
        let Some(mut cursor) = scope else {
            return Ok(None);
        };
        let key = (cursor.node, start);
        if let Some(path) = self.prior_paths.get(&key) {
            return Ok(path.get(&rule).map(|(p, _)| PriorNode { start, ..*p }));
        }
        let at = approximate.max(cursor.old_start);
        let mut path = PriorPath::default();
        loop {
            self.tick(0)?;
            let Some(node) = self.arena.node(cursor.node) else {
                break;
            };
            let exact = cursor.start == start || cursor.old_start == at;
            if path.get(&node.rule).is_none_or(|(_, old_exact)| !old_exact) {
                path.insert(node.rule, (cursor, exact));
            }
            if at < cursor.old_start || at >= cursor.old_start + node.width {
                break;
            }
            let offset = at - cursor.old_start;
            let next = if let Some(sequence) = self.arena.sequence(cursor.node) {
                self.work = self
                    .work
                    .saturating_add(u64::from(sequence.len().max(1).ilog2()));
                self.tick(0)?;
                sequence.locate(u64::from(offset)).map(|(_, edge, within)| {
                    let end = at - within as u32 + edge.extent;
                    let old_start = end - self.arena.node(edge.node).unwrap().width;
                    PriorNode {
                        node: edge.node,
                        start: self
                            .reusable
                            .current_position(old_start)
                            .unwrap_or(old_start),
                        old_start,
                    }
                })
            } else {
                self.work = self.work.saturating_add(u64::from(node.child_count()));
                self.tick(0)?;
                let mut previous = cursor.old_start;
                let mut chosen = None;
                let mut score = 0;
                for edge in self.arena.children(cursor.node) {
                    let end = previous + edge.extent;
                    let child = self.arena.node(edge.node).unwrap();
                    let old_start = end - child.width;
                    if previous <= at && at <= end {
                        let rank = 1
                            + u8::from(old_start == at) * 4
                            + u8::from(old_start <= at && at < end) * 2;
                        if rank > score {
                            score = rank;
                            chosen = Some(PriorNode {
                                node: edge.node,
                                start: self
                                    .reusable
                                    .current_position(old_start)
                                    .unwrap_or(old_start),
                                old_start,
                            });
                        }
                    }
                    previous = end;
                }
                chosen
            };
            let Some(next) = next else { break };
            cursor = next;
        }
        let result = path.get(&rule).map(|(p, _)| PriorNode { start, ..*p });
        // Hints are optional construction accelerators. Keep only a bounded
        // recent generation instead of retaining paths for the whole file.
        let budget = (self.cache_budget as usize / 4).min(2 * 1024 * 1024);
        let bytes = path
            .capacity()
            .saturating_mul(2 * std::mem::size_of::<(u16, (PriorNode, bool))>())
            .saturating_add(64);
        let directory = (self.prior_paths.len() + 1)
            .next_power_of_two()
            .saturating_mul(2 * (std::mem::size_of::<((SubtreeId, u32), PriorPath)>() + 1))
            .saturating_add(64);
        if self.prior_paths.len() >= 4096
            || self
                .prior_paths_bytes
                .saturating_add(bytes)
                .saturating_add(directory)
                > budget
        {
            self.prior_paths.clear();
            self.prior_paths.shrink_to_fit();
            self.prior_paths_bytes = 0;
        }
        if bytes.saturating_add(256) <= budget {
            self.prior_paths_bytes += bytes;
            self.prior_paths.insert(key, path);
        }
        Ok(result)
    }
    pub(super) fn child_buffer(
        &mut self,
        rule: u16,
        start: usize,
    ) -> Result<Box<Children>, Diagnostic> {
        let prior = self.find_prior(rule, start as u32)?.and_then(|p| {
            self.arena
                .sequence(p.node)
                .map(|s| (p.node, p.old_start, s))
        });
        let mut buffer = self.edge_buffers.pop().unwrap_or_default();
        buffer.reset(start, prior);
        Ok(buffer)
    }
    pub(super) fn consider(
        &mut self,
        _mark: Mark,
        node: Handle,
        precedence: u32,
        winner: &mut Option<Winner>,
    ) {
        let rank = (self.position, precedence);
        if winner.as_ref().is_none_or(|w| rank > (w.end, w.precedence)) {
            self.arena.retain(node.node);
            if let Some(old) = winner.take() {
                self.arena.release(old.node.node);
                for tie in old.ties {
                    self.arena.release(tie.node);
                }
            }
            *winner = Some(Winner {
                end: self.position,
                precedence,
                node,
                ties: Vec::new(),
            });
        } else if let Some(winner) = winner {
            if rank == (winner.end, winner.precedence) {
                self.arena.retain(node.node);
                winner.ties.push(node);
            }
        }
    }
    /// Commits the best candidate. Tied candidates are kept, as in Nitrogen,
    /// under one Ambiguous node of the extensible `point`; see
    /// [`Language::is_ambiguity`].
    pub(super) fn accept_winner(
        &mut self,
        mark: Mark,
        point: u16,
        winner: Option<Winner>,
    ) -> Result<Option<Handle>, Diagnostic> {
        self.restore(mark);
        let Some(winner) = winner else {
            return Ok(None);
        };
        self.position = winner.end;
        if winner.ties.is_empty() || winner.node == NO_NODE {
            for tie in winner.ties {
                self.arena.release(tie.node);
            }
            self.arena.adopt(winner.node.node);
            return Ok(Some(winner.node));
        }
        let held: Vec<Handle> = std::iter::once(winner.node).chain(winner.ties).collect();
        // A transparent candidate is its one element, as in `stand_in`.
        let candidates: Vec<Handle> = held
            .iter()
            .map(|&candidate| {
                let current = self.arena.node(candidate.node).expect("built node");
                if !self.language.rules[current.rule as usize].transparent
                    || current.child_count() != 1
                {
                    return candidate;
                }
                let child = self
                    .arena
                    .children(candidate.node)
                    .next()
                    .expect("one child");
                let width = self.arena.node(child.node).unwrap().width;
                Handle {
                    node: child.node,
                    start: candidate.start + child.extent - width,
                    width,
                }
            })
            .collect();
        let start = candidates
            .iter()
            .map(|c| c.start)
            .min()
            .unwrap_or(mark.position as u32);
        let mut children = Children::new(start as usize, None);
        for candidate in &candidates {
            children.push(
                Edge {
                    label: 0,
                    node: *candidate,
                },
                None,
            );
        }
        let result = self.add_node(point, start as usize, &children);
        self.ambiguities += 1;
        for candidate in held {
            self.arena.release(candidate.node);
        }
        result.map(Some)
    }
    pub(super) fn add_node(
        &mut self,
        rule: u16,
        start: usize,
        children: &Children,
    ) -> Result<Handle, Diagnostic> {
        if self.in_token > 1 {
            return Ok(NO_NODE);
        }
        let node = self.arena.add_prepared(
            rule,
            (self.position - start) as u32,
            children.iter(),
            children.prior_node(),
            children.prepare(),
        )?;
        Ok(Handle {
            node,
            start: start as u32,
            width: (self.position - start) as u32,
        })
    }
    /// `add_node` and committing it over `mark`'s temporaries.
    pub(super) fn add_committed_node(
        &mut self,
        mark: usize,
        rule: u16,
        start: usize,
        children: &Children,
    ) -> Result<Handle, Diagnostic> {
        if self.in_token > 1 {
            return Ok(NO_NODE);
        }
        let node = self.arena.add_committed(
            mark,
            rule,
            (self.position - start) as u32,
            children.iter(),
            children.prior_node(),
            children.prepare(),
        )?;
        Ok(Handle {
            node,
            start: start as u32,
            width: (self.position - start) as u32,
        })
    }
    pub(super) fn hole(&self, _category: u16) -> Option<usize> {
        None
    }
    pub(super) fn rule(
        &mut self,
        id: u16,
        minimum: u32,
        depth: u32,
    ) -> Result<Option<Handle>, Diagnostic> {
        let at = self.position as u32;
        let checkpoint = std::mem::replace(&mut self.checkpoint_next, false);
        let key = Key {
            rule: id,
            minimum: self.key_minimum(id, minimum),
            in_token: self.in_token.min(2) as u8,
            context: self.language.context_key(id, self.context),
        };
        // Facts are kept for the outermost `FACT_LEVELS` levels of repeated
        // elements only. A recovery probe that waits for a failure fact here
        // still gets its checkpoint.
        let checkpoint = checkpoint
            && (self.fact_level < FACT_LEVELS || self.failure_checkpoint == Some((at, key)));
        let old = self.reusable.get(at, key);
        let current = checkpoint
            .then(|| self.facts.get(&(at, key)).copied())
            .flatten();
        // Facts may have been produced by a different recognition specialization
        // or a higher frame budget. An over-depth fact is not proof that normal
        // recognition needs that depth; decline reuse and run the recognizer.
        if let Some(hit) = old
            .or(current)
            .filter(|hit| depth.saturating_add(hit.depth) <= self.limits.parser_frames)
        {
            self.tick(depth.saturating_add(hit.depth))?;
            self.max_depth = self.max_depth.max(depth.saturating_add(hit.depth));
            self.source.observe(u64::from(at) + hit.observed_offset);
            self.position = at as usize + hit.end_offset as usize;
            self.census_consumed();
            self.furthest = self
                .furthest
                .max(at as usize + hit.furthest_offset as usize);
            if old.is_some() {
                self.stats.reused_subtrees += u64::from(hit.root != SubtreeId::NONE);
                let range = [at, self.position as u32];
                if range[0] == range[1] {
                } else if let Some(last) = self
                    .reused_ranges
                    .last_mut()
                    .filter(|last| last[0] <= range[0] && range[0] <= last[1])
                {
                    last[1] = last[1].max(range[1]);
                } else {
                    self.reused_ranges.push(range);
                }
            } else {
                self.stats.memo_hits += 1;
            }
            if hit.root == SubtreeId::NONE {
                return Ok(None);
            }
            self.arena.clone_temporary(hit.root);
            return Ok(Some(Handle {
                node: hit.root,
                start: at + hit.root_offset,
                width: self.arena.node(hit.root).expect("cached subtree").width,
            }));
        }
        if !checkpoint {
            return self.rule_inner(id, minimum, depth);
        }
        let prior = [self.reusable.construction_position(at), Some(at)]
            .into_iter()
            .flatten()
            .find_map(|old_at| {
                let hit = self.prior.get(old_at, key)?;
                self.arena.node(hit.root)?;
                let old_start = old_at + hit.root_offset;
                Some(PriorNode {
                    node: hit.root,
                    start: self
                        .reusable
                        .current_position(old_start)
                        .unwrap_or(old_start),
                    old_start,
                })
            });
        if let Some(prior) = prior {
            self.prior_nodes.push(prior);
        }
        let saved_observed = self.source.replace_observed(u64::from(at));
        let saved_depth = std::mem::replace(&mut self.max_depth, depth);
        let saved_furthest = std::mem::replace(&mut self.furthest, at as usize);
        self.fact_level += 1;
        let result = self.rule_inner(id, minimum, depth);
        self.fact_level -= 1;
        if prior.is_some() {
            self.prior_nodes.pop();
        }
        let observed = self.source.replace_observed(saved_observed);
        self.source.observe(observed);
        let local_depth = std::mem::replace(&mut self.max_depth, saved_depth);
        self.max_depth = self.max_depth.max(local_depth);
        let local_furthest = std::mem::replace(&mut self.furthest, saved_furthest);
        self.furthest = self.furthest.max(local_furthest);
        let record = match result {
            Ok(Some(root)) if root != NO_NODE => Some(root),
            Ok(None) if self.failure_checkpoint == Some((at, key)) => Some(NO_NODE),
            _ => None,
        };
        if let Some(root) = record {
            if !self.language.rules[id as usize].lexical
                && (root == NO_NODE || self.position > at as usize)
            {
                let hit = Hit {
                    root: root.node,
                    root_offset: if root == NO_NODE { 0 } else { root.start - at },
                    end_offset: if root == NO_NODE {
                        0
                    } else {
                        self.position as u32 - at
                    },
                    observed_offset: observed.saturating_sub(u64::from(at)),
                    furthest_offset: (local_furthest as u32).saturating_sub(at),
                    depth: local_depth.saturating_sub(depth),
                };
                // Failed outer probes are a disposable lookup cache, not live output.
                // Bound their metadata independently of graph ownership.
                if root == NO_NODE
                    && self.pending_failures >= (self.cache_budget as usize / 512).max(1)
                    && !self.facts.contains_key(&(at, key))
                {
                    return result;
                }
                self.arena.retain_cache(root.node);
                if let Some(old) = self.facts.insert((at, key), hit) {
                    self.pending_failures -= usize::from(old.root == SubtreeId::NONE);
                    self.arena.release_cache(old.root);
                } else {
                    // Grow in step with the fact log rather than doubling.
                    let spare = self
                        .facts
                        .capacity()
                        .saturating_sub(self.pending_order.len());
                    if self.pending_order.len() == self.pending_order.capacity() && spare > 0 {
                        self.pending_order.reserve_exact(spare);
                    }
                    self.pending_order.push_back((at, key));
                }
                self.pending_failures += usize::from(root == NO_NODE);
            }
        }
        result
    }
    pub(super) fn rule_inner(
        &mut self,
        id: u16,
        minimum: u32,
        depth: u32,
    ) -> Result<Option<Handle>, Diagnostic> {
        let lexical = self
            .language
            .rules
            .get(id as usize)
            .is_some_and(|r| r.lexical);
        if !lexical || self.options.token_children {
            return self.match_rule(id, minimum, depth);
        }
        if self.optimize_recognition
            && self.in_token == 0
            && !matches!(self.language.rules[id as usize].expr, Expr::Pratt { .. })
        {
            if self.entry_rejects(id, &self.language.rules[id as usize]) {
                self.tick(depth)?;
                return Ok(None);
            }
            return self.token_rule(id, minimum, depth);
        }
        self.in_token += 1;
        let result = self.match_rule(id, minimum, depth);
        self.in_token -= 1;
        match result {
            Ok(Some(_)) if self.in_token > 0 => Ok(Some(NO_NODE)),
            other => other,
        }
    }
    /// A lexical rule called from syntax where it may start.
    pub(super) fn token_rule(
        &mut self,
        id: u16,
        minimum: u32,
        depth: u32,
    ) -> Result<Option<Handle>, Diagnostic> {
        // Reading one character again costs less than remembering it.
        if !self.single_character(id) {
            return self.lexical_cached(id, minimum, depth);
        }
        self.in_token += 1;
        let result = self
            .native_lexical(id, depth)
            .unwrap_or_else(|| self.match_rule(id, minimum, depth));
        self.in_token -= 1;
        result
    }
    pub(super) fn native_lexical(
        &mut self,
        id: u16,
        depth: u32,
    ) -> Option<Result<Option<Handle>, Diagnostic>> {
        let start = self.position;
        Some(if self.native_consume(id, depth)? {
            self.lexical_leaf(id, start).map(Some)
        } else {
            Ok(None)
        })
    }
    /// `native_lexical` without the leaf: whether the rule matched, with the
    /// cursor after it.
    fn native_consume(&mut self, id: u16, depth: u32) -> Option<bool> {
        let start = self.position;
        let (end, work, scan_depth, observed) = self.scan(id, start, depth)?;
        self.work = self.work.saturating_add(work);
        self.max_depth = self.max_depth.max(scan_depth);
        self.source.observe(observed);
        self.stats.native_lexical_calls += 1;
        self.stats.native_lexical_work = self.stats.native_lexical_work.saturating_add(work);
        let Some(end) = end else {
            self.furthest = self.furthest.max(start);
            return Some(false);
        };
        self.position = end;
        self.census_consumed();
        Some(true)
    }
    /// Whether lexical rule `id` is one character of a class.
    fn single_character(&self, id: u16) -> bool {
        matches!(
            self.language.rules[id as usize].expr,
            Expr::Class(_) | Expr::NotClass(_) | Expr::Any
        )
    }
    /// One character of `text(…)` matched into a buffer that only counts:
    /// the call's charges and count without a leaf to discard. `None` defers
    /// to the ordinary call.
    fn discarded_character(&mut self, id: u16, depth: u32, out: &mut Children) -> Option<bool> {
        let rule = &self.language.rules[id as usize];
        if !out.is_sink()
            || !rule.lexical
            || rule.alias
            || !self.optimize_recognition
            || self.in_token != 0
            || self.options.token_children
            || !self.single_character(id)
        {
            return None;
        }
        let matched = self.native_consume(id, depth)?;
        self.checkpoint_next = false;
        if matched {
            out.push(
                Edge {
                    label: 0,
                    node: NO_NODE,
                },
                None,
            );
        }
        Some(matched)
    }
    /// The ASCII characters that repetitions of `inner`, counted into a sink,
    /// all match the same way: `inner` is one character of a class, or an
    /// ordered choice that tries one first. Bit `n` is character `n`.
    fn plain_run(&self, mut inner: &Expr, out: &Children) -> u128 {
        if !out.is_sink() || !self.optimize_recognition || self.in_token != 0 {
            return 0;
        }
        while let Expr::Choice([first, ..]) = inner {
            inner = first;
        }
        let Expr::Ref(id) = inner else {
            return 0;
        };
        let rule = &self.language.rules[*id as usize];
        if !rule.except.is_empty() {
            return 0;
        }
        let (ranges, negated) = match &rule.expr {
            Expr::Class(ranges) => (*ranges, false),
            Expr::NotClass(ranges) => (*ranges, true),
            _ => return 0,
        };
        let mut hits = 0u128;
        for &(low, high) in ranges.iter().filter(|(low, _)| low.is_ascii()) {
            let (low, high) = (low as u32, (high as u32).min(127));
            if low <= high {
                hits |= (u128::MAX >> (127 - (high - low))) << low;
            }
        }
        if negated { !hits } else { hits }
    }
    /// The work, and compiled scans with theirs, charged so far.
    fn scan_charges(&self) -> [u64; 3] {
        [
            self.work,
            self.stats.native_lexical_calls,
            self.stats.native_lexical_work,
        ]
    }
    /// After one iteration from `start` matched a `plain` character, matches
    /// the plain characters that follow, each with the charges that iteration
    /// had. `before` is the `scan_charges` it began with.
    fn repeat_plain(
        &mut self,
        plain: u128,
        start: usize,
        before: [u64; 3],
        maximum: u32,
        out: &mut Children,
    ) -> u32 {
        let is_plain = |byte: &u8| byte.is_ascii() && plain & (1 << *byte) != 0;
        let Some(text) = self.source.contiguous_text().map(str::as_bytes) else {
            return 0;
        };
        // Only a compiled scan of one plain character stands for the others.
        let [each, calls, lexical] = {
            let now = self.scan_charges();
            std::array::from_fn(|index| now[index] - before[index])
        };
        if self.position != start + 1 || !is_plain(&text[start]) || calls != 1 || each == 0 {
            return 0;
        }
        let left = self.work_budget.saturating_sub(self.work) / each;
        let maximum = (maximum as usize).min(left.min(usize::MAX as u64) as usize);
        let rest = &text[self.position..];
        let count = rest[..rest.len().min(maximum)]
            .iter()
            .take_while(|byte| is_plain(byte))
            .count();
        let work = self.work + count as u64 * each;
        if count == 0
            || self
                .cancellation
                .check(work, [self.position as u32; 2])
                .is_err()
        {
            return 0;
        }
        self.work = work;
        self.stats.native_lexical_calls += count as u64;
        self.stats.native_lexical_work += count as u64 * lexical;
        self.position += count;
        self.source.observe(self.position as u64);
        out.skip(count);
        count as u32
    }
    /// The node a lexical match from `start` to the current position yields.
    pub(super) fn lexical_leaf(&mut self, id: u16, start: usize) -> Result<Handle, Diagnostic> {
        let rule = &self.language.rules[id as usize];
        if rule.alias && !self.options.alias_nodes && rule.owner.is_none() {
            return Ok(NO_NODE);
        }
        self.add_node(id, start, &Children::new(start, None))
    }
    /// A compiled scanner's verdict at `start`, publishing nothing: its end
    /// when matched, logical work, depth and observation. `None` without a
    /// scanner, contiguous text or a valid native verdict.
    pub(super) fn scan(
        &mut self,
        id: u16,
        start: usize,
        depth: u32,
    ) -> Option<(Option<usize>, u64, u32, u64)> {
        let lexers = self.lexers?;
        let source = self.source.contiguous_text()?;
        self.scan_with(lexers, source, id, start, depth)
    }
    /// `scan` over explicit scanners and contiguous text.
    pub(super) fn scan_with(
        &mut self,
        lexers: &crate::lexical::CompiledLexers,
        source: &str,
        id: u16,
        start: usize,
        depth: u32,
    ) -> Option<(Option<usize>, u64, u32, u64)> {
        let scanner = lexers.scanners.get(id as usize).copied().flatten()?;
        let mut context = crate::lexical::LexicalContext::new(
            source,
            start,
            self.work_budget.saturating_sub(self.work),
            self.limits.parser_frames,
            self.stack_base,
            self.stack_budget,
        );
        let matched = scanner(&mut context, depth)?;
        // Validate the publication boundary even for host-supplied callbacks.
        let end = context.position();
        if end < start || end > source.len() || !source.is_char_boundary(end) {
            return None;
        }
        Some((
            matched.then_some(end),
            context.work,
            context.max_depth,
            context.observed,
        ))
    }
    /// `lexical_cached` for a prediction, which needs only the end: the same
    /// memo hit, or the same scan, charges and memo entry, without the leaf.
    /// `None` defers to the full call (no scanner or a declined scan).
    pub(super) fn lexical_predicted(
        &mut self,
        id: u16,
        at: usize,
        depth: u32,
    ) -> Option<Result<Option<usize>, Diagnostic>> {
        let key = MemoKey::new(id, at as u32, 0, 0x80);
        if let Some(entry) = self.memo.iter().find_map(|m| m.get(&key)).copied() {
            if let Err(error) = self.tick(depth) {
                return Some(Err(error));
            }
            self.stats.memo_hits += 1;
            self.stats.lexical_cache_hits += 1;
            let (observed, relative_depth) = entry.replay();
            let maximum = depth.saturating_add(relative_depth);
            self.max_depth = self.max_depth.max(maximum);
            if maximum > self.limits.parser_frames {
                return Some(Err(Diagnostic::new(
                    "limit",
                    [at as u32; 2],
                    "parser depth/work limit exceeded",
                )));
            }
            self.source.observe(observed);
            return Some(Ok(match entry {
                Memo::Fail { .. } => None,
                Memo::Hit { end, .. } | Memo::Scanned { end, .. } => Some(end),
            }));
        }
        let (end, work, scan_depth, observed) = self.scan(id, at, depth)?;
        self.work = self.work.saturating_add(work);
        self.stats.native_lexical_calls += 1;
        self.stats.native_lexical_work = self.stats.native_lexical_work.saturating_add(work);
        let local_depth = depth.max(scan_depth);
        self.max_depth = self.max_depth.max(local_depth);
        self.source.observe(observed);
        // The leaf this match would build weighs a bare node, unless the rule
        // is an alias that builds none.
        let rule = &self.language.rules[id as usize];
        let weight = if rule.alias && !self.options.alias_nodes && rule.owner.is_none() {
            0
        } else {
            32
        };
        let cost = weight + 256;
        if self.memo_cost[0] + cost > 2 * 1024 * 1024 || self.memo[0].len() >= self.memo_capacity {
            self.rotate_memo();
        }
        let relative_depth = local_depth.saturating_sub(depth);
        let entry = match end {
            None => Memo::Fail {
                furthest: at,
                observed,
                depth: relative_depth,
            },
            Some(end) => Memo::Scanned {
                end,
                furthest: 0,
                observed,
                depth: relative_depth,
            },
        };
        self.memo[0].insert(key, entry);
        self.memo_cost[0] += cost;
        Some(Ok(end))
    }
    pub(super) fn lexical_cached(
        &mut self,
        id: u16,
        minimum: u32,
        depth: u32,
    ) -> Result<Option<Handle>, Diagnostic> {
        // Pratt's context byte is 0..=2. The high bit reserves a separate
        // namespace while sharing the existing bounded generations/ownership.
        let key = MemoKey::new(id, self.position as u32, minimum, 0x80);
        if let Some(entry) = self.memo.iter().find_map(|m| m.get(&key)).copied() {
            self.tick(depth)?;
            self.stats.memo_hits += 1;
            self.stats.lexical_cache_hits += 1;
            let (observed, relative_depth) = entry.replay();
            let maximum = depth.saturating_add(relative_depth);
            self.max_depth = self.max_depth.max(maximum);
            if maximum > self.limits.parser_frames {
                return Err(Diagnostic::new(
                    "limit",
                    [self.position as u32; 2],
                    "parser depth/work limit exceeded",
                ));
            }
            self.source.observe(observed);
            return match entry {
                Memo::Fail { furthest, .. } => {
                    self.furthest = self.furthest.max(furthest);
                    Ok(None)
                }
                Memo::Hit {
                    end,
                    furthest,
                    root,
                    ..
                } => {
                    self.arena.clone_temporary(root.node);
                    self.position = end;
                    self.census_consumed();
                    self.furthest = self.furthest.max(furthest);
                    Ok(Some(root))
                }
                Memo::Scanned {
                    end,
                    furthest,
                    observed,
                    depth: relative_depth,
                } => {
                    // Build the leaf a lexical miss would have built, and
                    // hold it in the entry as that miss would have.
                    let start = self.position;
                    self.position = end;
                    self.census_consumed();
                    self.furthest = self.furthest.max(furthest);
                    let root = self.lexical_leaf(id, start)?;
                    self.arena.retain_cache(root.node);
                    let hit = Memo::Hit {
                        end,
                        furthest,
                        root,
                        observed,
                        depth: relative_depth,
                    };
                    if let Some(slot) = self.memo.iter_mut().find_map(|m| m.get_mut(&key)) {
                        *slot = hit;
                    }
                    Ok(Some(root))
                }
            };
        }
        let saved_observed = self.source.replace_observed(self.position as u64);
        let saved_depth = std::mem::replace(&mut self.max_depth, depth);
        let saved_furthest = std::mem::replace(&mut self.furthest, 0);
        self.in_token += 1;
        let result = self
            .native_lexical(id, depth)
            .unwrap_or_else(|| self.match_rule(id, minimum, depth));
        self.in_token -= 1;
        let observed = self.source.replace_observed(saved_observed);
        self.source.observe(observed);
        let local_depth = std::mem::replace(&mut self.max_depth, saved_depth);
        self.max_depth = self.max_depth.max(local_depth);
        let furthest = std::mem::replace(&mut self.furthest, saved_furthest);
        self.furthest = self.furthest.max(furthest);
        let root = result?;
        if root.is_some() {
            self.census_consumed();
        }
        let weight = root.map_or(0, |root| self.arena.weight(root.node));
        if weight > 8192 * 64 {
            return Ok(root);
        }
        let cost = weight as usize + 256;
        if self.memo_cost[0] + cost > 2 * 1024 * 1024 || self.memo[0].len() >= self.memo_capacity {
            self.rotate_memo();
        }
        let relative_depth = local_depth.saturating_sub(depth);
        let entry = match root {
            None => Memo::Fail {
                furthest,
                observed,
                depth: relative_depth,
            },
            Some(root) => {
                self.arena.retain_cache(root.node);
                Memo::Hit {
                    end: self.position,
                    furthest,
                    root,
                    observed,
                    depth: relative_depth,
                }
            }
        };
        self.memo[0].insert(key, entry);
        self.memo_cost[0] += cost;
        Ok(root)
    }
    pub(super) fn stand_in(&mut self, node: Handle) -> Handle {
        if node == NO_NODE {
            return node;
        }
        let current = self.arena.node(node.node).expect("built node");
        if !self.language.rules[current.rule as usize].transparent || current.child_count() != 1 {
            return node;
        }
        let child = self
            .arena
            .children(node.node)
            .next()
            .expect("one transparent child");
        let width = self.arena.node(child.node).unwrap().width;
        self.arena.replace_last_temporary(node.node, child.node);
        Handle {
            node: child.node,
            start: node.start + child.extent - width,
            width,
        }
    }
    #[inline]
    pub(super) fn trivia(&mut self) -> Result<(), Diagnostic> {
        // Trivia at a position is fixed by the source: skip it once, then
        // replay its end, observation and logical work. One physical check
        // covers a replay.
        if !(self.optimize_recognition && self.compiled.is_some()) {
            return self.trivia_scan();
        }
        let start = self.position;
        // A printable ASCII character other than `/` begins no trivia. Account
        // for it as a scan that finds none does.
        if let Some(b'!'..=b'.' | b'0'..=b'~') = self.source.byte(start) {
            self.charge(1, 0)?;
            let read = 1 + usize::from(self.language.trivia.comments());
            self.source.observe((start + read) as u64);
            self.stats.trivia_fast_skips += 1;
            return Ok(());
        }
        self.trivia_cached(start)
    }
    fn trivia_cached(&mut self, start: usize) -> Result<(), Diagnostic> {
        if let Some((end, observed, steps)) = self.tokens.trivia(start) {
            self.tick_steps(steps as usize, 0)?;
            self.position = end;
            self.source.observe(observed);
            return Ok(());
        }
        let saved = self.source.replace_observed(start as u64);
        let work = self.work;
        let result = self.trivia_scan();
        let observed = self.source.replace_observed(saved);
        self.source.observe(observed);
        result?;
        let steps = (self.work - work).min(u64::from(u32::MAX)) as u32;
        self.tokens
            .remember_trivia(start, self.position, observed, steps);
        Ok(())
    }
    pub(super) fn trivia_scan(&mut self) -> Result<(), Diagnostic> {
        loop {
            self.tick(0)?;
            let character = self.source.character(self.position);
            if let Some(c) = character.filter(|&c| self.language.trivia.whitespace(c)) {
                self.position += c.len_utf8();
            } else if !self.language.trivia.comments() {
                return Ok(());
            } else if self.optimize_recognition && self.compiled.is_some() && character != Some('/')
            {
                // Both original comment checks observe two bytes even when
                // their first byte cannot match. Preserve that dependency reach.
                self.source
                    .observe(self.position.saturating_add(2).min(self.source.len() + 1) as u64);
                self.stats.trivia_fast_skips += 1;
                return Ok(());
            } else if self.source.matches(self.position, "//") {
                self.position = self
                    .source
                    .find(self.position, "\n")
                    .unwrap_or(self.source.len());
            } else if self.source.matches(self.position, "/*") {
                if let Some(end) = self.source.find(self.position + 2, "*/") {
                    self.position = end + 2;
                } else if self.options.strict_comments {
                    return Err(Diagnostic::new(
                        "syntax",
                        [self.position as u32, self.source.len() as u32],
                        "unterminated comment",
                    ));
                } else {
                    self.position = self.source.len();
                }
            } else {
                return Ok(());
            }
        }
    }
    pub(super) fn intern(&mut self, label: &'g str) -> Result<u16, Diagnostic> {
        if label.is_empty() {
            return Ok(0);
        }
        let key = (label.as_ptr() as usize, label.len());
        if let Some(&id) = self.label_ids.get(&key) {
            return Ok(id);
        }
        let id = u16::try_from(self.labels.len()).map_err(|_| {
            Diagnostic::new(
                "limit",
                [self.position as u32; 2],
                "too many distinct labels",
            )
        })?;
        self.labels.push(label);
        self.label_ids.insert(key, id);
        Ok(id)
    }
    #[inline]
    pub(super) fn tick(&mut self, depth: u32) -> Result<(), Diagnostic> {
        self.work += 1;
        self.max_depth = self.max_depth.max(depth);
        let stack = crate::parser::stack_position_inline().abs_diff(self.stack_base);
        if stack > self.stack_budget
            || depth > self.limits.parser_frames
            || self.work > self.work_budget
        {
            return Err(self.tick_error(stack));
        }
        self.cancellation
            .check(self.work, [self.position as u32; 2])?;
        Ok(())
    }
    /// `steps` ticks at one position, the deepest at `depth`, without the
    /// stack check: for steps that take no stack frame of their own.
    #[inline(always)]
    pub(super) fn charge(&mut self, steps: u64, depth: u32) -> Result<(), Diagnostic> {
        self.work += steps;
        self.max_depth = self.max_depth.max(depth);
        if depth > self.limits.parser_frames || self.work > self.work_budget {
            // As single ticks would: stop at the first excess.
            self.work = self.work.min(self.work_budget.saturating_add(1));
            return Err(self.tick_error(0));
        }
        self.cancellation
            .check(self.work, [self.position as u32; 2])
    }
    /// The stack limit takes precedence over the depth and work limits.
    #[cold]
    #[inline(never)]
    pub(super) fn tick_error(&self, stack: usize) -> Diagnostic {
        let message = if stack > self.stack_budget {
            crate::parser::STACK_EXHAUSTED
        } else {
            "parser depth/work limit exceeded"
        };
        Diagnostic::new("limit", [self.position as u32; 2], message)
    }
    /// Whether rule `id`, entered at the current position (after trivia, for
    /// a syntax rule), fails at its first step because its first-token set
    /// excludes the next character. A rejection records the furthest
    /// position that step would and observes the character decided on; the
    /// caller then restores its mark as for any failed attempt.
    #[inline]
    pub(super) fn entry_rejects(&mut self, id: u16, rule: &Rule) -> bool {
        if self.optimize_recognition
            && (!rule.lexical || !matches!(rule.expr, Expr::Pratt { .. }))
            && !self
                .dispatch
                .start(id)
                .allows(self.source.character(self.position))
        {
            self.furthest = self.furthest.max(self.position);
            return true;
        }
        false
    }
    /// Census only: records that a match reached the current position.
    /// Within a token only a whole lexical match counts, so partial character
    /// matches of a token that fails are not consumption.
    #[inline(always)]
    pub(super) fn census_consumed(&mut self) {
        #[cfg(feature = "census")]
        if self.in_token == 0 {
            self.census_high = self.census_high.max(self.position);
        }
    }
    /// Census only: starts measuring how far matches reach from here; the
    /// returned value goes to `census_reach_end`.
    #[inline(always)]
    pub(super) fn census_reach_begin(&mut self) -> usize {
        #[cfg(feature = "census")]
        {
            std::mem::replace(&mut self.census_high, self.position)
        }
        #[cfg(not(feature = "census"))]
        {
            0
        }
    }
    /// Census only: whether any match since `census_reach_begin` passed
    /// `start`; merges the enclosing reach back.
    #[inline(always)]
    pub(super) fn census_reach_end(&mut self, saved: usize, start: usize) -> bool {
        #[cfg(feature = "census")]
        {
            let local = std::mem::replace(&mut self.census_high, saved);
            self.census_high = self.census_high.max(local);
            local > start
        }
        #[cfg(not(feature = "census"))]
        {
            let _ = (saved, start);
            false
        }
    }
    /// Census only: ends a lookahead begun with `census_reach_begin`, leaving
    /// the reach as it was before: what lookahead matched is not consumption.
    #[inline(always)]
    pub(super) fn census_reach_discard(&mut self, saved: usize) {
        #[cfg(feature = "census")]
        {
            self.census_high = saved;
        }
        #[cfg(not(feature = "census"))]
        {
            let _ = saved;
        }
    }
    /// Runs one alternative or candidate of a census `decision`. A failed
    /// attempt counts as consuming input when some match within it passed
    /// its start; lookahead and trivia do not count. Parser state is
    /// untouched: the census keeps its own high-water mark.
    #[inline(always)]
    pub(super) fn counted<T>(
        &mut self,
        decision: &mut census::Decision,
        attempt: impl FnOnce(&mut Self) -> Result<T, Diagnostic>,
        failed: impl FnOnce(&T) -> bool,
    ) -> Result<T, Diagnostic> {
        if !decision.active() {
            return attempt(self);
        }
        decision.attempted();
        let start = self.position;
        let work = self.work;
        let wasted = census::wasted_total();
        let saved = self.census_reach_begin();
        let result = attempt(self);
        let consumed = self.census_reach_end(saved, start);
        if let Ok(value) = &result {
            if failed(value) {
                let spent = self.work.saturating_sub(work);
                decision.failed(consumed, spent);
                census::wasted(wasted, spent);
            }
        }
        result
    }
    pub(super) fn match_rule(
        &mut self,
        id: u16,
        minimum: u32,
        depth: u32,
    ) -> Result<Option<Handle>, Diagnostic> {
        // A rule's body decides for itself whether operands pass through arms.
        let saved = std::mem::replace(&mut self.operand_arms, false);
        let result = self.match_rule_entered(id, minimum, depth);
        self.operand_arms = saved;
        result
    }
    fn match_rule_entered(
        &mut self,
        id: u16,
        minimum: u32,
        depth: u32,
    ) -> Result<Option<Handle>, Diagnostic> {
        self.tick(depth)?;
        let rule = self
            .language
            .rules
            .get(id as usize)
            .ok_or_else(|| Diagnostic::new("grammar", [0, 0], "invalid rule identity"))?;
        let _census_rule = census::RuleGuard::enter(id);
        if rule.reads != 0 {
            census::context_rule();
        }
        let mark = self.mark();
        if !rule.lexical {
            self.trivia()?;
            if self.entry_rejects(id, rule) {
                self.restore(mark);
                return Ok(None);
            }
        }
        let start = self.position;
        let prior = self.find_prior(id, start as u32)?;
        if let Some(prior) = prior {
            self.prior_nodes.push(prior);
        }
        let result = if self.optimize_recognition
            && self.in_token == 0
            && matches!(rule.expr, Expr::Lexical(_))
        {
            self.lexical_block_cached(id, minimum, depth, mark, start)
        } else {
            self.match_contents(id, minimum, depth, mark, start)
        };
        if prior.is_some() {
            self.prior_nodes.pop();
        }
        result
    }
    /// `match_contents` for a rule whose body is a lexical block, memoized:
    /// a lexical block often parses again what an alternative beside it has
    /// just parsed, as `"""…"""u8` lexes the raw string that the plain raw
    /// string alternative lexed. Like the memoized Pratt points, an entry
    /// records its own reads, depth and failure reach, so a replay observes
    /// exactly what the recognition did.
    fn lexical_block_cached(
        &mut self,
        id: u16,
        minimum: u32,
        depth: u32,
        mark: Mark,
        start: usize,
    ) -> Result<Option<Handle>, Diagnostic> {
        // Pratt's context byte is 0..=2 and lexical tokens use 0x80; lexical
        // blocks, matched only outside tokens, take 0x40.
        let key = MemoKey::new(id, start as u32, minimum, 0x40)
            .with_flags(self.language.context_key(id, self.context));
        if let Some(entry) = self.memo.iter().find_map(|m| m.get(&key)).copied() {
            self.stats.memo_hits += 1;
            let (observed, relative_depth) = entry.replay();
            let maximum = depth.saturating_add(relative_depth);
            self.max_depth = self.max_depth.max(maximum);
            if maximum > self.limits.parser_frames {
                return Err(Diagnostic::new(
                    "limit",
                    [start as u32; 2],
                    "parser depth/work limit exceeded",
                ));
            }
            self.source.observe(observed);
            return match entry {
                Memo::Fail { furthest, .. } => {
                    self.furthest = self.furthest.max(furthest);
                    self.restore(mark);
                    Ok(None)
                }
                Memo::Hit {
                    end,
                    furthest,
                    root,
                    ..
                } => {
                    self.arena.clone_temporary(root.node);
                    self.position = end;
                    self.census_consumed();
                    self.furthest = self.furthest.max(furthest);
                    Ok(Some(root))
                }
                Memo::Scanned { .. } => unreachable!("lexical block keys hold no lexical scans"),
            };
        }
        let saved_observed = self.source.replace_observed(start as u64);
        let saved_depth = std::mem::replace(&mut self.max_depth, depth);
        let saved_furthest = std::mem::replace(&mut self.furthest, 0);
        let result = self.match_contents(id, minimum, depth, mark, start);
        let observed = self.source.replace_observed(saved_observed);
        self.source.observe(observed);
        let local_depth = std::mem::replace(&mut self.max_depth, saved_depth);
        self.max_depth = self.max_depth.max(local_depth);
        let furthest = std::mem::replace(&mut self.furthest, saved_furthest);
        self.furthest = self.furthest.max(furthest);
        let result = result?;
        let weight = result.map_or(0, |root| self.arena.weight(root.node));
        if weight > 8192 * 64 {
            return Ok(result);
        }
        let cost = weight as usize + 256;
        if self.memo_cost[0] + cost > 2 * 1024 * 1024 || self.memo[0].len() >= self.memo_capacity {
            self.rotate_memo();
        }
        let relative_depth = local_depth.saturating_sub(depth);
        let entry = match result {
            None => Memo::Fail {
                furthest,
                observed,
                depth: relative_depth,
            },
            Some(root) => {
                self.arena.retain_cache(root.node);
                Memo::Hit {
                    end: self.position,
                    furthest,
                    root,
                    observed,
                    depth: relative_depth,
                }
            }
        };
        self.memo[0].insert(key, entry);
        self.memo_cost[0] += cost;
        Ok(result)
    }
    pub(super) fn match_contents(
        &mut self,
        id: u16,
        minimum: u32,
        depth: u32,
        mark: Mark,
        start: usize,
    ) -> Result<Option<Handle>, Diagnostic> {
        let rule = &self.language.rules[id as usize];
        if let Expr::Pratt {
            prefixes,
            infixes,
            memoize,
        } = rule.expr
        {
            return if memoize {
                self.pratt(id, prefixes, infixes, minimum, depth + 1)
            } else {
                self.pratt_uncached(id, prefixes, infixes, minimum, depth + 1)
            };
        }
        if !rule.lexical {
            if let Some(length) = self.hole(id) {
                self.position += length;
                return self
                    .add_node(id, start, &Children::new(start, None))
                    .map(Some);
            }
        }
        let mut children = self.child_buffer(id, start)?;
        let lexical_failure_base = self.furthest;
        // Only a direct final reference to the extensible point is an operand.
        // Enclosed expressions start a fresh precedence context, as in Nitrogen.
        let compiled = self
            .compiled
            .filter(|_| self.optimize_recognition && !rule.lexical)
            .and_then(|p| p.bodies.get(id as usize).copied().flatten());
        let matched = if let Some(body) = compiled {
            self.stats.native_syntax_calls += 1;
            let afresh = self.parses_afresh();
            let direct = std::mem::replace(&mut self.direct, afresh);
            let matched = body(
                &mut SyntaxContext::new(self, &mut children),
                minimum,
                depth + 1,
            );
            self.direct = direct;
            self.resumed(matched)?
        } else if rule.operand_arms {
            self.operand_arms = true;
            let matched = self.expression(
                &rule.expr,
                rule.lexical,
                rule.owner,
                minimum,
                depth + 1,
                &mut children,
            );
            self.operand_arms = false;
            matched?
        } else if rule.owner.is_some() {
            let parts = match &rule.expr {
                Expr::Sequence(parts) => *parts,
                expr => std::slice::from_ref(expr),
            };
            let mut matched = true;
            for (index, part) in parts.iter().enumerate() {
                let owner = if index + 1 == parts.len() {
                    rule.owner
                } else {
                    None
                };
                if !self.expression(part, rule.lexical, owner, minimum, depth + 1, &mut children)? {
                    matched = false;
                    break;
                }
            }
            matched
        } else {
            self.expression(&rule.expr, rule.lexical, None, 0, depth + 1, &mut children)?
        };
        if rule.lexical {
            self.furthest = lexical_failure_base;
        }
        if !matched
            || rule
                .except
                .iter()
                .any(|text| text.len() == self.position - start && self.source.matches(start, text))
        {
            self.furthest = self
                .furthest
                .max(if rule.lexical { start } else { self.position });
            Self::recycle(&mut self.edge_buffers, children);
            self.restore(mark);
            return Ok(None);
        }
        // An alias builds no node: its one child stands in, labeled by the
        // reference to the alias. With no child, nothing remains, except for
        // an extensible alternative, which must yield an operand node.
        if rule.alias
            && !self.options.alias_nodes
            && (children.len() == 1 || (children.is_empty() && rule.owner.is_none()))
        {
            let node = children.first_node().unwrap_or(NO_NODE);
            self.arena.commit(mark.trail, node.node);
            Self::recycle(&mut self.edge_buffers, children);
            return Ok(Some(node));
        }
        let result = self.add_committed_node(mark.trail, id, start, &children);
        Self::recycle(&mut self.edge_buffers, children);
        result.map(Some)
    }
    /// Charge alternatives excluded before reaching their recognizers. One
    /// physical check covers them, as in `tick_steps`.
    pub(super) fn skip_alternatives(
        &mut self,
        count: usize,
        at: usize,
        depth: u32,
    ) -> Result<(), Diagnostic> {
        if count != 0 {
            self.tick_steps(count, depth)?;
            self.furthest = self.furthest.max(at);
        }
        Ok(())
    }
    pub(super) fn expression(
        &mut self,
        expr: &'g Expr<'g>,
        lexical: bool,
        owner: Option<u16>,
        power: u32,
        depth: u32,
        out: &mut Children,
    ) -> Result<bool, Diagnostic> {
        self.tick(depth)?;
        if !lexical
            && matches!(
                expr,
                Expr::Literal(_) | Expr::Class(_) | Expr::NotClass(_) | Expr::Any | Expr::Ref(_)
            )
        {
            self.trivia()?;
        }
        let result = match expr {
            Expr::Any => {
                if let Some(c) = self.source.character(self.position) {
                    self.position += c.len_utf8();
                    self.census_consumed();
                    true
                } else {
                    false
                }
            }
            Expr::Context(flag) => self.context & (1 << flag) != 0,
            Expr::Scan { find, .. } => {
                let at = self.position;
                find(&crate::syntax::text::Tracked::new(&mut self.source), at).is_some()
            }
            Expr::Scope { flag, value, inner } => {
                let saved = self.context;
                if *value {
                    self.context |= 1 << flag;
                } else {
                    self.context &= !(1 << flag);
                }
                let matched = self.expression(inner, lexical, owner, power, depth + 1, out);
                self.context = saved;
                matched?
            }
            Expr::Predicate { positive, inner } => {
                if !lexical {
                    census::predicate();
                }
                let mark = self.mark();
                let furthest = self.furthest;
                let len = out.len();
                let reach = self.census_reach_begin();
                let matched = self.expression(inner, lexical, None, 0, depth + 1, out);
                self.census_reach_discard(reach);
                self.restore(mark);
                self.furthest = furthest;
                out.truncate(len);
                matched? == *positive
            }
            Expr::Literal(text) => {
                let keyword = !lexical
                    && text
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_alphabetic() || c == '_')
                    && text.chars().all(|c| c.is_alphanumeric() || c == '_');
                let end = self.position + text.len();
                let boundary = !keyword
                    || self
                        .source
                        .character(end)
                        .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
                if self.source.matches(self.position, text) && boundary {
                    self.position += text.len();
                    self.census_consumed();
                    true
                } else {
                    false
                }
            }
            Expr::Class(ranges) | Expr::NotClass(ranges) => {
                if let Some(c) = self.source.character(self.position).filter(|c| {
                    ranges.iter().any(|(a, b)| a <= c && c <= b)
                        != matches!(expr, Expr::NotClass(_))
                }) {
                    self.position += c.len_utf8();
                    self.census_consumed();
                    true
                } else {
                    false
                }
            }
            Expr::Ref(id) => {
                if let Some(matched) = self.discarded_character(*id, depth + 1, out) {
                    matched
                } else if let Some(node) = self.rule(
                    *id,
                    if self.language.operand_of(*id, owner) {
                        power
                    } else {
                        0
                    },
                    depth + 1,
                )? {
                    if node != NO_NODE {
                        out.push(
                            Edge { label: 0, node },
                            self.reusable.previous_position(node.start + node.width),
                        );
                    }
                    true
                } else {
                    false
                }
            }
            Expr::Label(label, inner) => {
                let from = out.len();
                let matched = self.expression(inner, lexical, owner, power, depth + 1, out)?;
                if out.len() > from {
                    let label = self.intern(label)?;
                    self.work = self.work.saturating_add((out.len() - from) as u64);
                    self.tick(depth)?;
                    out.label(from, label);
                }
                matched
            }
            Expr::Sequence(parts) => {
                let mut matched = true;
                for (index, part) in parts.iter().enumerate() {
                    let (owner, power) = if self.operand_arms && index + 1 == parts.len() {
                        (owner, power)
                    } else {
                        (None, 0)
                    };
                    if !self.expression(part, lexical, owner, power, depth + 1, out)? {
                        matched = false;
                        break;
                    }
                }
                matched
            }
            Expr::Choice(parts) => {
                let (owner, power) = if self.operand_arms {
                    (owner, power)
                } else {
                    (None, 0)
                };
                self.choice(expr, parts, lexical, depth, out, |parser, out, index| {
                    parser.expression(&parts[index], lexical, owner, power, depth + 1, out)
                })?
            }
            Expr::Repeat { inner, min, max } => {
                let mut count = 0;
                let plain = if lexical {
                    self.plain_run(inner, out)
                } else {
                    0
                };
                while count < *max {
                    let mark = self.mark();
                    let before = self.scan_charges();
                    let len = out.len();
                    let saved_checkpoint = self.checkpoint_next;
                    if *max > 1 && !lexical {
                        self.checkpoint_next = true;
                    }
                    // Repetitions inside lexical rules are token-level; see `choice`.
                    let census = (!lexical && census::active()).then(|| self.census_reach_begin());
                    let matched = self.expression(inner, lexical, None, 0, depth + 1, out);
                    let consumed = census.map(|saved| self.census_reach_end(saved, mark.position));
                    self.checkpoint_next = saved_checkpoint;
                    if !matched? {
                        if let Some(consumed) = consumed {
                            census::repeat_exit(consumed);
                        }
                        self.restore(mark);
                        out.truncate(len);
                        break;
                    }
                    if self.position == mark.position && *max > 1 {
                        return Err(Diagnostic::new(
                            "grammar",
                            [self.position as u32; 2],
                            "zero-width repetition",
                        ));
                    }
                    count += 1;
                    if plain != 0 {
                        count += self.repeat_plain(plain, mark.position, before, *max - count, out);
                    }
                }
                count >= *min
            }
            Expr::Pratt { .. } => {
                return Err(Diagnostic::new(
                    "grammar",
                    [0, 0],
                    "Pratt expressions must be rule roots",
                ));
            }
            Expr::Lexical(inner) => {
                let saved = std::mem::take(&mut self.widths);
                let matched = self.expression(inner, true, None, 0, depth + 1, out);
                self.widths = saved;
                matched?
            }
            Expr::Capture {
                slot,
                character,
                minimum,
            } => {
                let length = self.run_length(*character);
                if length >= *minimum {
                    self.widths[*slot as usize] = length;
                    self.position += length as usize * character.len_utf8();
                    true
                } else {
                    false
                }
            }
            Expr::Run {
                slot,
                character,
                mode,
            } => {
                let length = self.run_length(*character);
                match mode.consumed(length, self.widths[*slot as usize]) {
                    Some(count) => {
                        self.position += count as usize * character.len_utf8();
                        true
                    }
                    None => false,
                }
            }
            Expr::Text { rule, inner } => {
                let start = self.position;
                let mark = self.mark();
                let mut discarded = Children::sink(start);
                if self.expression(inner, true, None, 0, depth + 1, &mut discarded)?
                    && self.position > start
                {
                    // Drop the leaves the match built: the text is one leaf.
                    let end = self.position;
                    self.restore(mark);
                    self.position = end;
                    let node = self.add_node(*rule, start, &Children::new(start, None))?;
                    if node != NO_NODE {
                        out.push(
                            Edge { label: 0, node },
                            self.reusable.previous_position(node.start + node.width),
                        );
                    }
                    true
                } else {
                    false
                }
            }
            Expr::Node { rule, inner } => {
                let start = self.position;
                let mark = self.mark();
                let mut children = self.edge_buffers.pop().unwrap_or_default();
                children.reset(start, None);
                let matched = self.expression(inner, lexical, None, 0, depth + 1, &mut children);
                let result = match matched {
                    Ok(true) => self
                        .add_committed_node(mark.trail, *rule, start, &children)
                        .map(|node| {
                            if node != NO_NODE {
                                out.push(
                                    Edge { label: 0, node },
                                    self.reusable.previous_position(node.start + node.width),
                                );
                            }
                            true
                        }),
                    other => other,
                };
                Self::recycle(&mut self.edge_buffers, children);
                result?
            }
            Expr::Spaced(inner) => {
                self.trivia()?;
                self.expression(inner, true, None, 0, depth + 1, out)?
            }
            Expr::Bounded { boundary, inner } => self.bounded(boundary, inner, depth, out)?,
        };
        if !result {
            self.furthest = self.furthest.max(self.position);
        }
        Ok(result)
    }
    /// The length of the run of `character` at the cursor, observing the
    /// character that ends it.
    fn run_length(&mut self, character: char) -> u32 {
        let mut at = self.position;
        let mut length = 0;
        while self.source.character(at) == Some(character) {
            length += 1;
            at += character.len_utf8();
        }
        length
    }
    /// `bounded(B) { inner }`. The group runs in the flat recognizer over the
    /// input up to the end `B` finds, with a memo of its own, and its subtree
    /// is copied in: no memo entry, recognition fact, cached token or reused
    /// subtree here ever sees the shortened input. The owner's observation
    /// covers everything the finder read.
    fn bounded(
        &mut self,
        boundary: &str,
        inner: &'g Expr<'g>,
        depth: u32,
        out: &mut Children,
    ) -> Result<bool, Diagnostic> {
        let finder = crate::boundary::finder(boundary).ok_or_else(|| {
            Diagnostic::new(
                "grammar",
                [self.position as u32; 2],
                format!("unknown boundary finder {boundary}"),
            )
        })?;
        let start = self.position;
        let flat: std::borrow::Cow<'a, str> = match self.source.contiguous_text() {
            Some(text) => text.into(),
            None => {
                let text = self.source.source();
                std::borrow::Cow::Owned(text.slice([0, text.len()])?.into_owned())
            }
        };
        let end = match finder(&flat, start) {
            Some(end) if end > start && end <= flat.len() && flat.is_char_boundary(end) => end,
            Some(end) => {
                self.source.observe((end.min(flat.len()) + 1) as u64);
                return Ok(false);
            }
            None => {
                self.source.observe(flat.len() as u64 + 1);
                return Ok(false);
            }
        };
        self.source.observe(end as u64 + 1);
        let (matched, furthest, work, nodes, edges, labels, roots) = {
            let mut parser = crate::parser::Parser::new(
                self.language,
                &flat[..end],
                self.limits,
                crate::ParseOptions {
                    strict_comments: self.options.strict_comments,
                    alias_nodes: self.options.alias_nodes,
                    token_children: self.options.token_children,
                    conditional_symbols: self.options.conditional_symbols,
                },
                &[],
                self.stack_budget
                    .saturating_sub(crate::parser::stack_position().abs_diff(self.stack_base)),
            );
            parser.position = start;
            parser.furthest = start;
            parser.context = self.context;
            let mut roots = Vec::new();
            let matched = parser
                .expression(inner, false, None, 0, depth + 1, &mut roots)
                .and_then(|matched| {
                    if matched {
                        parser.trivia()?;
                    }
                    Ok(matched && parser.position == end)
                });
            (
                matched,
                parser.furthest,
                parser.work,
                std::mem::take(&mut parser.nodes),
                std::mem::take(&mut parser.edges),
                std::mem::take(&mut parser.labels),
                roots,
            )
        };
        self.work = self.work.saturating_add(work);
        self.tick(depth)?;
        self.furthest = self.furthest.max(furthest);
        if !matched? {
            return Ok(false);
        }
        for root in roots {
            let label = match labels[root.label as usize] {
                "" => 0,
                label => self.intern(label)?,
            };
            let node = self.import(&nodes, &edges, &labels, root.node)?;
            out.push(
                Edge { label, node },
                self.reusable.previous_position(node.start + node.width),
            );
        }
        self.position = end;
        Ok(true)
    }
    /// Copies a flat recognizer's subtree into the shared arena.
    fn import(
        &mut self,
        nodes: &[crate::Node],
        edges: &[crate::Edge],
        labels: &[&'g str],
        id: u32,
    ) -> Result<Handle, Diagnostic> {
        let node = nodes[id as usize];
        let start = node.span[0] as usize;
        let mut children = Children::new(start, None);
        let first = node.first_child as usize;
        for edge in &edges[first..first + node.child_count as usize] {
            let label = match labels[edge.label as usize] {
                "" => 0,
                label => self.intern(label)?,
            };
            let child = self.import(nodes, edges, labels, edge.node)?;
            children.push(Edge { label, node: child }, None);
        }
        let saved = std::mem::replace(&mut self.position, node.span[1] as usize);
        let result = self.add_node(node.rule, start, &children);
        self.position = saved;
        result
    }
}
