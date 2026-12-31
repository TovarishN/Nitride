//! Guarded cross-policy fusion. Certificates and staged roots remain local.
use super::{
    CompiledPolicy, PipelineRunner,
    execution::{map_error, validate_policy},
};
use crate::{
    semantic_optimizer::{
        ExecuteError, FusedRunner, FusionError, FusionMember, FusionOutput, Variant,
    },
    synthesis::constrained::PolicyRunError,
};

pub struct PolicyFusionMember<'a> {
    pub policy: &'a CompiledPolicy,
    pub inputs: &'a [usize],
}
pub struct FusedPolicyRunner<'a> {
    fused: FusedRunner,
    members: Vec<&'a CompiledPolicy>,
    fallback: Vec<PipelineRunner<'a>>,
    mappings: Vec<Vec<usize>>,
    local_inputs: Vec<Vec<f64>>,
    statuses: Vec<Result<Variant, PolicyRunError>>,
    output: Vec<Vec<f64>>,
}
impl<'a> FusedPolicyRunner<'a> {
    pub fn new(
        input_count: usize,
        members: &[PolicyFusionMember<'a>],
    ) -> Result<Self, FusionError> {
        use crate::semantic_optimizer::{MAX_FUSION_MEMBERS, MAX_FUSION_VALUES};
        if members.is_empty()
            || members.len() > MAX_FUSION_MEMBERS
            || input_count > MAX_FUSION_VALUES
        {
            return Err(FusionError::Limit);
        }
        let plans: Vec<_> = members
            .iter()
            .map(|m| {
                m.policy
                    .optimizer
                    .candidate(m.policy.preferred)
                    .expect("selected variant")
                    .execution_plan()
            })
            .collect();
        let descriptors: Vec<_> = plans
            .iter()
            .zip(members)
            .map(|(plan, m)| FusionMember {
                plan,
                inputs: m.inputs,
            })
            .collect();
        let fused = FusedRunner::new(input_count, &descriptors)?;
        Ok(Self {
            fused,
            members: members.iter().map(|m| m.policy).collect(),
            fallback: members.iter().map(|m| m.policy.runner()).collect(),
            mappings: members.iter().map(|m| m.inputs.to_vec()).collect(),
            local_inputs: members.iter().map(|m| vec![0.; m.inputs.len()]).collect(),
            statuses: vec![Ok(Variant::General); members.len()],
            output: members
                .iter()
                .map(|m| vec![0.; m.policy.policy.plan().outputs().len()])
                .collect(),
        })
    }
    pub fn evaluate(
        &mut self,
        input: &[f64],
    ) -> Result<FusionOutput<'_, PolicyRunError>, FusionError> {
        let result = self.fused.evaluate(input)?;
        let mut stats = result.stats;
        for (i, policy) in self.members.iter().enumerate() {
            let evaluated = match result.member(i).expect("member") {
                Ok((variant, staged)) => validate_policy(policy, staged)
                    .map(|()| (variant, &staged[..self.output[i].len()])),
                Err(ExecuteError::OutsideDomain(_)) => {
                    stats.fallback_members += 1;
                    // Dispatch to the original general core; never apply an
                    // in-domain optimization outside its certificate.
                    for (dst, &index) in self.local_inputs[i].iter_mut().zip(&self.mappings[i]) {
                        *dst = input[index];
                    }
                    self.fallback[i].evaluate(&self.local_inputs[i])
                }
                Err(error) => Err(map_error(policy, self.mappings[i].len(), error)),
            };
            self.statuses[i] = evaluated.map(|(variant, values)| {
                self.output[i].copy_from_slice(values);
                variant
            });
        }
        Ok(FusionOutput {
            statuses: &self.statuses,
            output: &self.output,
            stats,
        })
    }
}
