//! Explicit resource budgets and sample-checked numeric predicates.
//! Resource units are author estimates, not measured execution properties.
use super::*;
use crate::semantic_optimizer::{Interval, UnknownReason, correlation::Fact};

const MAX_CONSTRAINTS: usize = 256;
const MAX_SAMPLES: usize = 16;
const MAX_POLICY_STATES: usize = 4096;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resources {
    /// Additive estimated work units.
    pub work: u64,
    /// Additive estimated reserved scratch bytes (not measured peak).
    pub scratch: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub resources: Resources,
    pub steps: usize,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Predicate {
    Range {
        slot: SlotId,
        min: f64,
        max: f64,
    },
    Within {
        slot: SlotId,
        reference: SlotId,
        tolerance: f64,
    },
}
impl Predicate {
    fn mask(self) -> u64 {
        match self {
            Self::Range { slot, .. } => bit(slot),
            Self::Within {
                slot, reference, ..
            } => bit(slot) | bit(reference),
        }
    }
    pub(crate) fn slots(self) -> [SlotId; 2] {
        match self {
            Self::Range { slot, .. } => [slot, slot],
            Self::Within {
                slot, reference, ..
            } => [slot, reference],
        }
    }
    fn holds(self, values: &[f64]) -> bool {
        self.holds_with(|slot| values[slot.0])
    }
    pub(crate) fn holds_with(self, value: impl Fn(SlotId) -> f64) -> bool {
        match self {
            Self::Range { slot, min, max } => (min..=max).contains(&value(slot)),
            Self::Within {
                slot,
                reference,
                tolerance,
            } => (value(slot) - value(reference)).abs() <= tolerance,
        }
    }
    /// Common conservative proof calculus used by incremental search and
    /// the unified compiler certificate, including correlated difference bounds.
    pub(crate) fn interval_bounds(
        self,
        bound: impl Fn(SlotId) -> Option<Interval>,
        difference: impl Fn(SlotId, SlotId) -> Option<Interval>,
    ) -> (Option<Interval>, Interval) {
        match self {
            Self::Range { slot, min, max } => (
                bound(slot),
                Interval::new(min, max).expect("validated policy"),
            ),
            Self::Within {
                slot,
                reference,
                tolerance,
            } => (
                difference(slot, reference),
                Interval::new(-tolerance, tolerance).expect("validated policy"),
            ),
        }
    }
    /// Shared exact-bit guard emission, using caller-provided trusted slot expressions.
    pub(crate) fn emit_expression(self, value: impl Fn(SlotId) -> String) -> String {
        let literal = |v: f64| {
            format!(
                "BitConverter.Int64BitsToDouble(unchecked((long)0x{:016X}UL))",
                v.to_bits()
            )
        };
        match self {
            Self::Range { slot, min, max } => format!(
                "{} >= {} && {} <= {}",
                value(slot),
                literal(min),
                value(slot),
                literal(max)
            ),
            Self::Within {
                slot,
                reference,
                tolerance,
            } => format!(
                "Math.Abs({} - {}) <= {}",
                value(slot),
                value(reference),
                literal(tolerance)
            ),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Constraint {
    pub predicate: Predicate,
    pub span: [u32; 2],
}
#[derive(Debug)]
pub struct Policy<'s, 'a> {
    synthesis: &'s Synthesis<'a>,
    budget: Budget,
    resources: Vec<Resources>,
    constraints: Vec<Constraint>,
}
fn error(span: [u32; 2], message: &str) -> Vec<Diagnostic> {
    vec![Diagnostic::new("synthesis-policy", span, message)]
}
fn finite(word: &str) -> Option<f64> {
    word.parse::<f64>().ok().filter(|v| v.is_finite())
}

impl<'s, 'a> Policy<'s, 'a> {
    /// One policy per synthesis declaration, with complete resource metadata.
    pub fn parse(source: &str, synthesis: &'s Synthesis<'a>) -> Result<Self, Vec<Diagnostic>> {
        if source.len() > MAX_SOURCE {
            return Err(error([0, 0], "policy exceeds 1 MiB"));
        }
        let mut budget = None;
        let mut resources = vec![None; synthesis.rules.len()];
        let mut constraints = Vec::new();
        let mut offset = 0;
        let mut header = false;
        for raw in source.split_inclusive('\n') {
            let span = [
                offset as u32,
                (offset + raw.trim_end_matches(['\r', '\n']).len()) as u32,
            ];
            offset += raw.len();
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let fail = |message: &str| error(span, message);
            let words: Vec<_> = line.split_whitespace().collect();
            if !header {
                if words != ["policy", "1"] {
                    return Err(fail("expected policy 1 header"));
                }
                header = true;
                continue;
            }
            let slot = |name| synthesis.slot_id(name).ok_or_else(|| fail("unknown role"));
            let count = |word: &str| {
                word.parse::<u32>()
                    .map(u64::from)
                    .map_err(|_| fail("expected unsigned 32-bit integer"))
            };
            let predicate = match words.as_slice() {
                ["budget", "work", work, "scratch", scratch, "steps", steps] => {
                    if budget.is_some() {
                        return Err(fail("duplicate budget"));
                    }
                    let steps = count(steps)? as usize;
                    if steps > MAX_SLOTS {
                        return Err(fail("step budget exceeds 64"));
                    }
                    budget = Some(Budget {
                        resources: Resources {
                            work: count(work)?,
                            scratch: count(scratch)?,
                        },
                        steps,
                    });
                    continue;
                }
                ["resource", name, "work", work, "scratch", scratch] => {
                    let id = synthesis
                        .rule_id(name)
                        .ok_or_else(|| fail("unknown rule"))?;
                    if resources[id.0].is_some() {
                        return Err(fail("duplicate rule resource estimate"));
                    }
                    resources[id.0] = Some(Resources {
                        work: count(work)?,
                        scratch: count(scratch)?,
                    });
                    continue;
                }
                ["range", name, min, max] => {
                    let min = finite(min).ok_or_else(|| fail("invalid finite lower bound"))?;
                    let max = finite(max).ok_or_else(|| fail("invalid finite upper bound"))?;
                    if min > max {
                        return Err(fail("reversed range bounds"));
                    }
                    Predicate::Range {
                        slot: slot(name)?,
                        min,
                        max,
                    }
                }
                ["within", name, reference, tolerance] => {
                    let slot_id = slot(name)?;
                    let reference = slot(reference)?;
                    if synthesis.slots[slot_id.0].ty != synthesis.slots[reference.0].ty {
                        return Err(fail("tolerance requires identical nominal types"));
                    }
                    let tolerance = finite(tolerance)
                        .filter(|v| *v >= 0.0)
                        .ok_or_else(|| fail("invalid nonnegative finite tolerance"))?;
                    Predicate::Within {
                        slot: slot_id,
                        reference,
                        tolerance,
                    }
                }
                _ => return Err(fail("unknown policy declaration")),
            };
            if constraints.len() == MAX_CONSTRAINTS {
                return Err(fail("constraint budget exceeded (256)"));
            }
            constraints.push(Constraint { predicate, span });
        }
        if !header {
            return Err(error([0, 0], "missing policy header"));
        }
        let budget = budget.ok_or_else(|| error([0, 0], "missing resource budget"))?;
        let resources = resources
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| error([0, 0], "every rule requires a resource estimate"))?;
        Ok(Self {
            synthesis,
            budget,
            resources,
            constraints,
        })
    }
    pub fn synthesis(&self) -> &Synthesis<'a> {
        self.synthesis
    }
    pub fn budget(&self) -> Budget {
        self.budget
    }
    pub fn resources(&self) -> &[Resources] {
        &self.resources
    }
    pub fn constraints(&self) -> &[Constraint] {
        &self.constraints
    }
}

/// Sample rows use the exact available-role order, not declaration order.
#[derive(Clone, Copy, Debug)]
pub struct PolicyRequest<'a> {
    pub search: Request<'a>,
    pub samples: &'a [&'a [f64]],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyRequestError {
    Search(RequestError),
    StateLimit,
    SampleCount,
    DomainCount { expected: usize, actual: usize },
    SampleLength { sample: usize },
    NonfiniteInput { sample: usize, slot: SlotId },
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rejection {
    Resource {
        rule: RuleId,
        used: Resources,
        steps: usize,
    },
    Nonfinite {
        rule: RuleId,
        sample: usize,
    },
    Constraint {
        rule: Option<RuleId>,
        constraint: usize,
        span: [u32; 2],
        sample: usize,
    },
}
#[derive(Clone, Debug, Default)]
pub struct Rejections {
    pub resource: usize,
    pub nonfinite: usize,
    pub constraint: usize,
    /// First encountered evidence in each category (bounded, deterministic).
    pub first_resource: Option<Rejection>,
    pub first_nonfinite: Option<Rejection>,
    pub first_constraint: Option<Rejection>,
}
impl Rejections {
    fn record(&mut self, r: Rejection) {
        let (count, first) = match r {
            Rejection::Resource { .. } => (&mut self.resource, &mut self.first_resource),
            Rejection::Nonfinite { .. } => (&mut self.nonfinite, &mut self.first_nonfinite),
            Rejection::Constraint { .. } => (&mut self.constraint, &mut self.first_constraint),
        };
        *count += 1;
        if first.is_none() {
            *first = Some(r);
        }
    }
}
#[derive(Clone, Debug)]
pub struct PolicyPlan {
    plan: SynthesizedPlan,
    resources: Resources,
    constraints: Vec<Constraint>,
    sample_count: usize,
}
impl PolicyPlan {
    pub fn plan(&self) -> &SynthesizedPlan {
        &self.plan
    }
    pub fn resources(&self) -> Resources {
        self.resources
    }
    pub fn constraints(&self) -> &[Constraint] {
        &self.constraints
    }
    pub fn sample_count(&self) -> usize {
        self.sample_count
    }
}
#[derive(Clone, Debug)]
pub struct PolicyResult {
    pub status: SearchStatus,
    pub plan: Option<PolicyPlan>,
    pub blocked: Vec<BlockedRule>,
    pub rejections: Rejections,
    pub examined: usize,
    pub states: usize,
    pub exhaustion: Option<SearchLimit>,
}

/// Failure of the conservative proof, not a counterexample to the program.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProofRejection {
    Numeric {
        rule: RuleId,
        span: [u32; 2],
        reason: UnknownReason,
    },
    Predicate {
        rule: Option<RuleId>,
        constraint: usize,
        span: [u32; 2],
        bound: Option<Interval>,
        required: Interval,
    },
}
#[derive(Clone, Debug, Default)]
pub struct ProofRejections {
    pub numeric: usize,
    pub predicate: usize,
    pub first_numeric: Option<ProofRejection>,
    pub first_predicate: Option<ProofRejection>,
}
impl ProofRejections {
    fn record(&mut self, rejection: ProofRejection) {
        let (count, first) = match rejection {
            ProofRejection::Numeric { .. } => (&mut self.numeric, &mut self.first_numeric),
            ProofRejection::Predicate { .. } => (&mut self.predicate, &mut self.first_predicate),
        };
        *count += 1;
        if first.is_none() {
            *first = Some(rejection);
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertifiedStatus {
    Found,
    NoCertifiedPlan,
    NoOptimizedPlan,
    BudgetExceeded,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RankingStats {
    pub certified_goals: usize,
    pub rejected_goals: usize,
    /// Published only after exhaustive ranked search succeeds.
    pub best_score: Option<u64>,
}
#[derive(Clone, Debug)]
pub struct CertifiedResult {
    pub status: CertifiedStatus,
    pub search: PolicyResult,
    pub proof_rejections: ProofRejections,
    pub ranking: Option<RankingStats>,
}

// A set of exact selected rule IDs identifies a pure immutable DAG. Unlike a
// role-mask key, it cannot collapse distinct producers with different values
// or costs. Only topological permutations of the same DAG are deduplicated.
type RuleSet = [u64; MAX_RULES / 64];
type GoalRanker<'a> = dyn FnMut(&PolicyPlan) -> Option<u64> + 'a;
struct Candidate {
    mask: u64,
    selected: RuleSet,
    values: Vec<[f64; MAX_SLOTS]>,
    bounds: Option<Box<[Option<Fact>; MAX_SLOTS]>>,
    cost: u64,
    resources: Resources,
    steps: usize,
    parent: Option<(usize, RuleId)>,
}
impl Policy<'_, '_> {
    /// Uniform-cost search over candidate DAGs. All costs are positive.
    /// Constraints require their referenced roles even if not requested outputs.
    /// A finite sample promises no correctness beyond those specific rows.
    pub fn plan(&self, request: PolicyRequest<'_>) -> Result<PolicyResult, PolicyRequestError> {
        self.search(request, None, None).map(|result| result.search)
    }
    /// Search for the least declared-cost strategy admitted by conservative
    /// whole-domain proofs. Samples are optional here; if supplied, they must
    /// also satisfy the original policy. NoCertifiedPlan is not infeasibility.
    pub fn plan_certified(
        &self,
        request: PolicyRequest<'_>,
        domain: &[Interval],
    ) -> Result<CertifiedResult, PolicyRequestError> {
        self.search(request, Some(domain), None)
    }
    /// Internal bounded search over ordered certified goal prefixes. No
    /// topological-permutation deduplication: schedule can affect register use.
    pub(crate) fn plan_certified_ranked(
        &self,
        request: PolicyRequest<'_>,
        domain: &[Interval],
        rank: &mut GoalRanker<'_>,
    ) -> Result<CertifiedResult, PolicyRequestError> {
        self.search(request, Some(domain), Some(rank))
    }
    pub(crate) fn validate_search_request(
        &self,
        request: Request<'_>,
    ) -> Result<(u64, u64), PolicyRequestError> {
        let masks = self
            .synthesis
            .validate_request(request)
            .map_err(PolicyRequestError::Search)?;
        if request.max_states > MAX_POLICY_STATES {
            return Err(PolicyRequestError::StateLimit);
        }
        Ok(masks)
    }
    fn search(
        &self,
        request: PolicyRequest<'_>,
        domain: Option<&[Interval]>,
        mut rank: Option<&mut GoalRanker<'_>>,
    ) -> Result<CertifiedResult, PolicyRequestError> {
        let s = self.synthesis;
        let r = request.search;
        let (start, mut goals) = self.validate_search_request(r)?;
        if let Some(domain) = domain
            && domain.len() != r.available.len()
        {
            return Err(PolicyRequestError::DomainCount {
                expected: r.available.len(),
                actual: domain.len(),
            });
        }
        if request.samples.len() > MAX_SAMPLES
            || (domain.is_none() && !self.constraints.is_empty() && request.samples.is_empty())
        {
            return Err(PolicyRequestError::SampleCount);
        }
        let mut values = Vec::with_capacity(request.samples.len());
        for (sample, row) in request.samples.iter().enumerate() {
            if row.len() != r.available.len() {
                return Err(PolicyRequestError::SampleLength { sample });
            }
            let mut v = [0.0; MAX_SLOTS];
            for (&slot, &x) in r.available.iter().zip(*row) {
                if !x.is_finite() {
                    return Err(PolicyRequestError::NonfiniteInput { sample, slot });
                }
                v[slot.0] = x;
            }
            values.push(v);
        }
        for c in &self.constraints {
            goals |= c.predicate.mask();
        }
        let initial = Candidate {
            mask: start,
            selected: [0; MAX_RULES / 64],
            values,
            bounds: domain.map(|domain| {
                let mut bounds = Box::new([None; MAX_SLOTS]);
                for (&slot, &bound) in r.available.iter().zip(domain) {
                    bounds[slot.0] = Some(Fact::atom(slot.0, bound));
                }
                bounds
            }),
            cost: 0,
            resources: Resources::default(),
            steps: 0,
            parent: None,
        };
        let mut candidates = vec![initial];
        let mut seen = std::collections::HashSet::from([candidates[0].selected]);
        let mut work = Work {
            budget: r.budget,
            examined: 0,
        };
        let mut rejections = Rejections::default();
        let mut proof_rejections = ProofRejections::default();
        let ranked = rank.is_some();
        let mut ranking = ranked.then(RankingStats::default);
        let mut best: Option<(u64, u64, usize)> = None;
        let mut blocked = Vec::new();
        let mut blocked_seen = vec![false; s.rules.len()];
        let mut gates = HashMap::<EntityId, Gate>::new();
        let mut queue = BinaryHeap::from([Reverse((0u64, 0usize))]);
        let masks: Vec<_> = s
            .rules
            .iter()
            .map(|rule| rule.inputs.iter().fold(0, |mask, &id| mask | bit(id)))
            .collect();
        let search = (|| {
            if let Some(rejection) = self.check_new_constraints(&candidates[0], None, &mut work)? {
                rejections.record(rejection);
                return Ok(None);
            }
            if let Some(rejection) = self.check_new_proofs(&candidates[0], None, &mut work)? {
                proof_rejections.record(rejection);
                return Ok(None);
            }
            let origins = if start & goals == goals {
                Vec::new()
            } else {
                s.algebra
                    .available_origins(r.context, &mut work)
                    .map_err(|()| SearchLimit::Work)?
            };
            while let Some(Reverse((_, at))) = queue.pop() {
                if candidates[at].mask & goals == goals {
                    if let Some(rank) = &mut rank {
                        // Explicit deterministic work charge for materialization,
                        // proof/variant lowering, and predicate inspection.
                        // Counts are abstract budget units, not CPU instructions.
                        let units = 1
                            + 16 * (r.available.len() + candidates[at].steps)
                            + 2 * self.constraints.len();
                        for _ in 0..units {
                            work.spend().map_err(|()| SearchLimit::Work)?;
                        }
                        let plan = self.materialize(request, &candidates, &gates, at);
                        let stats = ranking.as_mut().expect("ranked search");
                        stats.certified_goals += 1;
                        if let Some(score) = rank(&plan) {
                            let key = (score, candidates[at].cost, at);
                            if best.is_none_or(|prior| key < prior) {
                                best = Some(key);
                            }
                        } else {
                            stats.rejected_goals += 1;
                        }
                        // A goal prefix is a complete strategy. Never append
                        // irrelevant rules after it has already met all goals.
                        continue;
                    }
                    return Ok(Some(at));
                }
                for (i, rule) in s.rules.iter().enumerate() {
                    work.spend().map_err(|()| SearchLimit::Work)?;
                    let prior = &candidates[at];
                    if prior.mask & masks[i] != masks[i] || prior.mask & bit(rule.output) != 0 {
                        continue;
                    }
                    let mut selected = prior.selected;
                    selected[i / 64] |= 1 << (i % 64);
                    if !ranked && seen.contains(&selected) {
                        continue;
                    }
                    let estimates = self.resources[i];
                    let used = Resources {
                        work: prior.resources.work + estimates.work,
                        scratch: prior.resources.scratch + estimates.scratch,
                    };
                    let steps = prior.steps + 1;
                    if used.work > self.budget.resources.work
                        || used.scratch > self.budget.resources.scratch
                        || steps > self.budget.steps
                    {
                        rejections.record(Rejection::Resource {
                            rule: RuleId(i),
                            used,
                            steps,
                        });
                        continue;
                    }
                    let gate = match gates.entry(rule.operation) {
                        std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                        std::collections::hash_map::Entry::Vacant(e) => e.insert(
                            s.algebra
                                .gate(rule.operation, &origins, &mut work)
                                .map_err(|()| SearchLimit::Work)?,
                        ),
                    };
                    if let Gate::Blocked {
                        missing,
                        dependency,
                    } = gate
                    {
                        if !blocked_seen[i] {
                            blocked_seen[i] = true;
                            blocked.push(BlockedRule {
                                rule: RuleId(i),
                                missing: *missing,
                                dependency: *dependency,
                            });
                        }
                        continue;
                    }
                    let mut next = Candidate {
                        mask: prior.mask | bit(rule.output),
                        selected,
                        values: prior.values.clone(),
                        bounds: prior.bounds.clone(),
                        cost: prior.cost + u64::from(rule.cost),
                        resources: used,
                        steps,
                        parent: Some((at, RuleId(i))),
                    };
                    let mut rejected = false;
                    for (sample, row) in next.values.iter_mut().enumerate() {
                        work.spend().map_err(|()| SearchLimit::Work)?;
                        let value = rule
                            .intrinsic
                            .apply(row[rule.inputs[0].0], row[rule.inputs.last().unwrap().0]);
                        if !value.is_finite() {
                            rejections.record(Rejection::Nonfinite {
                                rule: RuleId(i),
                                sample,
                            });
                            rejected = true;
                            break;
                        }
                        row[rule.output.0] = value;
                    }
                    if rejected {
                        continue;
                    }
                    if let Some(rejection) =
                        self.check_new_constraints(&next, Some((RuleId(i), prior.mask)), &mut work)?
                    {
                        rejections.record(rejection);
                        continue;
                    }
                    if let Some(bounds) = &mut next.bounds {
                        work.spend().map_err(|()| SearchLimit::Work)?;
                        let a = bounds[rule.inputs[0].0].expect("available role proof");
                        let b =
                            bounds[rule.inputs.last().unwrap().0].expect("available role proof");
                        match Fact::compute(rule.output.0, rule.intrinsic, a, b) {
                            Ok(bound) => bounds[rule.output.0] = Some(bound),
                            Err(reason) => {
                                proof_rejections.record(ProofRejection::Numeric {
                                    rule: RuleId(i),
                                    span: rule.span,
                                    reason,
                                });
                                continue;
                            }
                        }
                    }
                    if let Some(rejection) =
                        self.check_new_proofs(&next, Some((RuleId(i), prior.mask)), &mut work)?
                    {
                        proof_rejections.record(rejection);
                        continue;
                    }
                    if candidates.len() == r.max_states {
                        return Err(SearchLimit::States);
                    }
                    if !ranked {
                        seen.insert(selected);
                    }
                    queue.push(Reverse((next.cost, candidates.len())));
                    candidates.push(next);
                }
            }
            Ok(best.map(|(_, _, at)| at))
        })();
        let (status, plan, exhaustion) = match search {
            Ok(Some(at)) => {
                if let Some(stats) = &mut ranking {
                    stats.best_score = best.map(|(score, _, _)| score);
                }
                (
                    SearchStatus::Found,
                    Some(self.materialize(request, &candidates, &gates, at)),
                    None,
                )
            }
            Ok(None) => (SearchStatus::NoPlan, None, None),
            Err(limit) => (SearchStatus::BudgetExceeded, None, Some(limit)),
        };
        let certified_status = match status {
            SearchStatus::Found => CertifiedStatus::Found,
            SearchStatus::NoPlan if ranking.is_some_and(|stats| stats.certified_goals > 0) => {
                CertifiedStatus::NoOptimizedPlan
            }
            SearchStatus::NoPlan => CertifiedStatus::NoCertifiedPlan,
            SearchStatus::BudgetExceeded => CertifiedStatus::BudgetExceeded,
        };
        Ok(CertifiedResult {
            status: certified_status,
            search: PolicyResult {
                status,
                plan,
                blocked,
                rejections,
                examined: work.examined,
                states: candidates.len(),
                exhaustion,
            },
            proof_rejections,
            ranking,
        })
    }

    fn materialize(
        &self,
        request: PolicyRequest<'_>,
        candidates: &[Candidate],
        gates: &HashMap<EntityId, Gate>,
        mut at: usize,
    ) -> PolicyPlan {
        let s = self.synthesis;
        let cost = candidates[at].cost;
        let resources = candidates[at].resources;
        let mut steps = Vec::new();
        while let Some((parent, rule_id)) = candidates[at].parent {
            let rule = s.rules[rule_id.0].clone();
            let Gate::Ready(requirements) = &gates[&rule.operation] else {
                unreachable!()
            };
            steps.push(Step {
                rule_id,
                rule,
                requirements: requirements.clone(),
            });
            at = parent;
        }
        steps.reverse();
        PolicyPlan {
            plan: SynthesizedPlan {
                slots: s.slots.clone(),
                inputs: request.search.available.to_vec(),
                outputs: request.search.goals.to_vec(),
                steps,
                cost,
            },
            resources,
            constraints: self.constraints.clone(),
            sample_count: request.samples.len(),
        }
    }

    fn check_new_proofs(
        &self,
        candidate: &Candidate,
        prior: Option<(RuleId, u64)>,
        work: &mut Work,
    ) -> Result<Option<ProofRejection>, SearchLimit> {
        let Some(bounds) = &candidate.bounds else {
            return Ok(None);
        };
        for (constraint, c) in self.constraints.iter().enumerate() {
            work.spend().map_err(|()| SearchLimit::Work)?;
            let mask = c.predicate.mask();
            if candidate.mask & mask != mask || prior.is_some_and(|(_, p)| p & mask == mask) {
                continue;
            }
            let (bound, required) = c.predicate.interval_bounds(
                |slot| bounds[slot.0].map(|f| f.bound),
                |left, right| bounds[left.0]?.difference(bounds[right.0]?),
            );
            if !bound.is_some_and(|b| required.encloses(b)) {
                return Ok(Some(ProofRejection::Predicate {
                    rule: prior.map(|(r, _)| r),
                    constraint,
                    span: c.span,
                    bound,
                    required,
                }));
            }
        }
        Ok(None)
    }

    fn check_new_constraints(
        &self,
        candidate: &Candidate,
        prior: Option<(RuleId, u64)>,
        work: &mut Work,
    ) -> Result<Option<Rejection>, SearchLimit> {
        for (constraint, c) in self.constraints.iter().enumerate() {
            work.spend().map_err(|()| SearchLimit::Work)?;
            let mask = c.predicate.mask();
            if candidate.mask & mask != mask || prior.is_some_and(|(_, p)| p & mask == mask) {
                continue;
            }
            for (sample, values) in candidate.values.iter().enumerate() {
                work.spend().map_err(|()| SearchLimit::Work)?;
                if !c.predicate.holds(values) {
                    return Ok(Some(Rejection::Constraint {
                        rule: prior.map(|(r, _)| r),
                        constraint,
                        span: c.span,
                        sample,
                    }));
                }
            }
        }
        Ok(None)
    }
}

/// Numeric failures retain their original synthesis-rule evidence.
/// Constraint failures identify the policy declaration, not a sampled row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyRunError {
    Numeric(RunError),
    Constraint { index: usize, span: [u32; 2] },
}
pub struct PolicyRunner<'a> {
    runner: Runner<'a>,
    constraints: &'a [Constraint],
}
impl PolicyPlan {
    /// Checked evaluation for arbitrary subsequent inputs, not just samples.
    pub fn runner(&self) -> PolicyRunner<'_> {
        PolicyRunner {
            runner: self.plan.runner(),
            constraints: &self.constraints,
        }
    }
    /// Exact bit literals preserve all finite bounds, including subnormal and
    /// signed-zero values. Guards precede every output write.
    pub fn emit_csharp(&self) -> String {
        use std::fmt::Write as _;
        let mut guards = String::new();
        for (index, c) in self.constraints.iter().enumerate() {
            let expression = c.predicate.emit_expression(|slot| format!("v{}", slot.0));
            writeln!(guards, "        if (!({expression})) throw new ArithmeticException(\"policy constraint {index} at {}..{}\");", c.span[0], c.span[1]).unwrap();
        }
        self.plan
            .emit_csharp_with_guards("NitrideConstrainedPlan", &guards)
    }
}
impl PolicyRunner<'_> {
    pub fn evaluate(&mut self, input: &[f64]) -> Result<&[f64], PolicyRunError> {
        self.runner
            .compute(input)
            .map_err(PolicyRunError::Numeric)?;
        for (index, c) in self.constraints.iter().enumerate() {
            if !c.predicate.holds(&self.runner.values) {
                return Err(PolicyRunError::Constraint {
                    index,
                    span: c.span,
                });
            }
        }
        Ok(self.runner.publish())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{CATALOG, PROFILE, RELATIONS, SLOTS};
    use super::*;
    const RULES: &str = "rule error Error target position -> difference cost 1\nrule spring-force Spring gain difference -> spring cost 2\nrule negate Negate spring -> negative cost 1\n";
    const POLICY: &str = "policy 1\nbudget work 5 scratch 48 steps 3\nresource error work 1 scratch 8\nresource spring-force work 2 scratch 8\nresource negate work 1 scratch 8\n";

    #[test]
    fn exact_policy_contracts() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s = Synthesis::parse(&format!("{SLOTS}{RULES}"), &algebra, &[&profile]).unwrap();
        let p = Policy::parse(
            &format!("{POLICY}range spring -10 10\nwithin target position 0.5"),
            &s,
        )
        .unwrap();
        assert_eq!(p.budget().resources.work, 5);
        assert_eq!(p.resources()[1].scratch, 8);
        assert_eq!(p.constraints().len(), 2);
        for bad in [
            "range spring 5 1",
            "range spring NaN 5",
            "range unknown 0 1",
            "within target gain 1",
            "within target position -1",
            "within target position inf",
            "resource error work 0 scratch 0",
            "resource unknown work 0 scratch 0",
            "budget work 1 scratch 1 steps 1",
        ] {
            assert_eq!(
                Policy::parse(&format!("{POLICY}{bad}"), &s).unwrap_err()[0].category,
                "synthesis-policy",
                "{bad}"
            );
        }
        for bad in [
            POLICY.replace("policy 1", "policy 2"),
            POLICY.replace("resource negate work 1 scratch 8", ""),
            POLICY.replace("steps 3", "steps 65"),
            POLICY.replace("work 5", "work -1"),
        ] {
            assert!(Policy::parse(&bad, &s).is_err());
        }
    }
    #[test]
    fn search_retains_different_producers_and_budget_tradeoffs() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let rules = RULES.replace("difference cost 1", "difference cost 3");
        let s = Synthesis::parse(&format!("{SLOTS}slot approx Angle\n{rules}rule cheap Error target approx -> difference cost 1\n"), &algebra, &[&profile]).unwrap();
        let id = |n| s.slot_id(n).unwrap();
        let input = [id("target"), id("position"), id("gain"), id("approx")];
        let goals = [id("negative")];
        let ctx = [algebra.id("Ready").unwrap()];
        let rows: &[&[f64]] = &[&[3.0, 2.0, 2.0, 0.0], &[2.0, 1.0, 2.0, 0.0]];
        let search = Request {
            available: &input,
            goals: &goals,
            context: &ctx,
            budget: 10000,
            max_states: 100,
        };
        let req = PolicyRequest {
            search,
            samples: rows,
        };
        let policy_source = format!("{POLICY}resource cheap work 0 scratch 2\nrange spring 2 2");
        let p = Policy::parse(&policy_source, &s).unwrap();
        let result = p.plan(req).unwrap();
        assert_eq!(result.status, SearchStatus::Found);
        assert!(result.rejections.constraint > 0);
        let plan = result.plan.unwrap();
        assert_eq!(plan.plan().steps()[0].rule.name, "error");
        assert_eq!(plan.plan().cost(), 6);
        assert_eq!(
            plan.resources(),
            Resources {
                work: 4,
                scratch: 24
            }
        );
        let tight = Policy::parse(&policy_source.replace("work 5", "work 3"), &s).unwrap();
        let result = tight.plan(req).unwrap();
        assert_eq!(result.status, SearchStatus::NoPlan);
        assert!(result.rejections.resource > 0);
        assert!(result.rejections.constraint > 0);
        let relaxed = Policy::parse(
            &policy_source
                .replace("work 5", "work 3")
                .replace("range spring 2 2", "range spring 0 6"),
            &s,
        )
        .unwrap();
        assert_eq!(
            relaxed.plan(req).unwrap().plan.unwrap().plan().steps()[0]
                .rule
                .name,
            "cheap"
        );
        for (search, limit) in [
            (
                Request {
                    budget: 1,
                    ..search
                },
                SearchLimit::Work,
            ),
            (
                Request {
                    max_states: 1,
                    ..search
                },
                SearchLimit::States,
            ),
        ] {
            let result = p.plan(PolicyRequest { search, ..req }).unwrap();
            assert_eq!(result.status, SearchStatus::BudgetExceeded);
            assert_eq!(result.exhaustion, Some(limit));
            assert!(result.plan.is_none());
        }
        assert_eq!(
            p.plan(PolicyRequest {
                samples: &[],
                ..req
            })
            .unwrap_err(),
            PolicyRequestError::SampleCount
        );
        assert_eq!(
            p.plan(PolicyRequest {
                samples: &[&[0.0]],
                ..req
            })
            .unwrap_err(),
            PolicyRequestError::SampleLength { sample: 0 }
        );
        assert_eq!(
            p.plan(PolicyRequest {
                samples: &[&[f64::NAN, 2.0, 2.0, 0.0]],
                ..req
            })
            .unwrap_err(),
            PolicyRequestError::NonfiniteInput {
                sample: 0,
                slot: input[0]
            }
        );
    }
    #[test]
    fn guarded_plan_checks_unseen_values_and_hidden_roles() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s = Synthesis::parse(&format!("{SLOTS}{RULES}"), &algebra, &[&profile]).unwrap();
        let id = |n| s.slot_id(n).unwrap();
        let p = Policy::parse(
            &format!("{POLICY}range spring -4 4\nwithin target position 2"),
            &s,
        )
        .unwrap();
        let input = [id("target"), id("position"), id("gain")];
        let goals = [id("target")]; // constraint forces hidden spring intermediate
        let ctx = [algebra.id("Ready").unwrap()];
        let request = PolicyRequest {
            search: Request {
                available: &input,
                goals: &goals,
                context: &ctx,
                budget: 10000,
                max_states: 100,
            },
            samples: &[&[1.0, 0.0, 2.0]],
        };
        let plan = p.plan(request).unwrap().plan.unwrap();
        assert_eq!(plan.plan().steps().len(), 2);
        let mut runner = plan.runner();
        assert_eq!(runner.evaluate(&[1.0, 0.0, 2.0]).unwrap(), &[1.0]);
        assert_eq!(
            runner.evaluate(&[1.0, 0.0, 5.0]).unwrap_err(),
            PolicyRunError::Constraint {
                index: 0,
                span: p.constraints()[0].span
            }
        );
        assert_eq!(
            runner.evaluate(&[3.0, 0.0, 0.0]).unwrap_err(),
            PolicyRunError::Constraint {
                index: 1,
                span: p.constraints()[1].span
            }
        );
        assert!(matches!(
            runner.evaluate(&[2.0, 0.0, f64::MAX]),
            Err(PolicyRunError::Numeric(RunError::NonfiniteRule { .. }))
        ));
        assert_eq!(runner.evaluate(&[-1.0, 0.0, 2.0]).unwrap(), &[-1.0]);
        let emitted = plan.emit_csharp();
        assert!(emitted.contains("class NitrideConstrainedPlan"));
        assert!(emitted.contains("Math.Abs(v0 - v1)"));
        assert!(emitted.contains("0xC010000000000000UL"));
        assert!(emitted.rfind("policy constraint").unwrap() < emitted.find("output[0]").unwrap());
        // Already available invalid role is rejected before planning.
        let result = p
            .plan(PolicyRequest {
                samples: &[&[3.0, 0.0, 0.0]],
                ..request
            })
            .unwrap();
        assert_eq!(result.status, SearchStatus::NoPlan);
        assert!(matches!(
            result.rejections.first_constraint,
            Some(Rejection::Constraint {
                rule: None,
                constraint: 1,
                ..
            })
        ));
        // A sample that overflows must not yield a selected plan.
        let result = p
            .plan(PolicyRequest {
                samples: &[&[2.0, 0.0, f64::MAX]],
                ..request
            })
            .unwrap();
        assert_eq!(result.status, SearchStatus::NoPlan);
        assert_eq!(result.rejections.nonfinite, 1);
    }
    #[test]
    fn certified_search_discards_sample_feasible_unproven_producer() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let rules = RULES.replace("difference cost 1", "difference cost 3");
        let s = Synthesis::parse(&format!("{SLOTS}slot approx Angle\n{rules}rule cheap Error target approx -> difference cost 1\n"), &algebra, &[&profile]).unwrap();
        let id = |n| s.slot_id(n).unwrap();
        let p = Policy::parse(
            &format!("{POLICY}resource cheap work 0 scratch 2\nrange spring 0 2"),
            &s,
        )
        .unwrap();
        let inputs = [id("target"), id("position"), id("gain"), id("approx")];
        let goals = [id("negative")];
        let context = [algebra.id("Ready").unwrap()];
        let search = Request {
            available: &inputs,
            goals: &goals,
            context: &context,
            budget: 10000,
            max_states: 100,
        };
        let request = PolicyRequest {
            search,
            samples: &[&[1.0, 0.5, 2.0, 0.5]],
        };
        let domain = [
            Interval::new(1.0, 1.0).unwrap(),
            Interval::new(0.5, 1.0).unwrap(),
            Interval::new(2.0, 2.0).unwrap(),
            Interval::new(-1.0, 1.0).unwrap(),
        ];
        assert_eq!(
            p.plan(request).unwrap().plan.unwrap().plan().steps()[0]
                .rule
                .name,
            "cheap"
        );
        let certified = p.plan_certified(request, &domain).unwrap();
        assert_eq!(certified.status, CertifiedStatus::Found);
        assert!(certified.proof_rejections.predicate > 0);
        assert_eq!(certified.search.plan.unwrap().plan().cost(), 6);
        assert_eq!(
            p.plan_certified(
                PolicyRequest {
                    samples: &[],
                    ..request
                },
                &domain
            )
            .unwrap()
            .status,
            CertifiedStatus::Found
        );
        let mut wide = domain;
        wide[2] = Interval::new(2.0, f64::MAX).unwrap();
        let result = p.plan_certified(request, &wide).unwrap();
        assert_eq!(result.status, CertifiedStatus::NoCertifiedPlan);
        assert!(result.search.plan.is_none());
        assert!(result.proof_rejections.numeric > 0 || result.proof_rejections.predicate > 0);
        for (search, limit) in [
            (
                Request {
                    budget: 1,
                    ..search
                },
                SearchLimit::Work,
            ),
            (
                Request {
                    max_states: 1,
                    ..search
                },
                SearchLimit::States,
            ),
        ] {
            let result = p
                .plan_certified(PolicyRequest { search, ..request }, &domain)
                .unwrap();
            assert_eq!(result.status, CertifiedStatus::BudgetExceeded);
            assert_eq!(result.search.exhaustion, Some(limit));
            assert!(result.search.plan.is_none());
        }
        assert_eq!(
            p.plan_certified(request, &domain[..3]).unwrap_err(),
            PolicyRequestError::DomainCount {
                expected: 4,
                actual: 3
            }
        );
    }
    #[test]
    fn ranked_search_keeps_orderings_with_identical_rule_sets() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s = Synthesis::parse(&format!("{SLOTS}slot torque Torque\nslot negative2 Torque\nrule error Error target position -> difference cost 1\nrule neg Negate torque -> negative2 cost 1"), &algebra, &[&profile]).unwrap();
        let p = Policy::parse("policy 1\nbudget work 5 scratch 16 steps 2\nresource error work 1 scratch 8\nresource neg work 1 scratch 8", &s).unwrap();
        let id = |n| s.slot_id(n).unwrap();
        let request = PolicyRequest {
            search: Request {
                available: &[id("target"), id("position"), id("torque")],
                goals: &[id("difference"), id("negative2")],
                context: &[],
                budget: 10000,
                max_states: 100,
            },
            samples: &[],
        };
        let domain = [Interval::new(-1.0, 1.0).unwrap(); 3];
        let mut orderings = Vec::new();
        let mut rank = |plan: &PolicyPlan| {
            let order: Vec<_> = plan.plan().steps().iter().map(|s| s.rule_id).collect();
            let score = if order[0] == RuleId(1) { 0 } else { 1 };
            orderings.push(order);
            Some(score)
        };
        let result = p
            .plan_certified_ranked(request, &domain, &mut rank)
            .unwrap();
        assert_eq!(result.status, CertifiedStatus::Found);
        assert_eq!(result.ranking.unwrap().certified_goals, 2);
        assert_eq!(
            orderings,
            [vec![RuleId(0), RuleId(1)], vec![RuleId(1), RuleId(0)]]
        );
        assert_eq!(
            result.search.plan.unwrap().plan().steps()[0].rule_id,
            RuleId(1)
        );
    }
}
