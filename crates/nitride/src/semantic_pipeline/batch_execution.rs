//! Guarded independent-row batch execution. Group by admitted candidate and
//! region before applying a packed kernel. Never batch stateful transitions.
use super::{
    CompiledPartition, CompiledPolicy, PartitionRunError, RegionSelection,
    execution::{map_error, validate_policy},
};
use crate::{
    semantic_optimizer::{
        BatchError, BatchMode, BatchOutput, BatchRunner, BatchStats, MAX_BATCH_ROWS,
        MAX_BATCH_VALUES, Variant,
    },
    synthesis::constrained::PolicyRunError,
};

fn validate_capacity(capacity: usize) -> Result<(), BatchError> {
    if !(1..=MAX_BATCH_ROWS).contains(&capacity) {
        Err(BatchError::InvalidCapacity)
    } else {
        Ok(())
    }
}
impl CompiledPolicy {
    pub(super) fn batch_values(&self, capacity: usize) -> usize {
        let variants = [Variant::General, self.preferred()];
        let count = if self.preferred() == Variant::General {
            1
        } else {
            2
        };
        let candidate_values: usize = variants[..count]
            .iter()
            .map(|&v| {
                let c = self.optimizer.candidate(v).expect("admitted");
                self.policy.plan().inputs().len() + c.operations().len() + c.outputs().len()
            })
            .sum();
        capacity * (candidate_values + self.policy.plan().outputs().len())
    }
    pub fn batch_runner(
        &self,
        capacity: usize,
        mode: BatchMode,
    ) -> Result<PolicyBatchRunner<'_>, BatchError> {
        validate_capacity(capacity)?;
        if self.batch_values(capacity) > MAX_BATCH_VALUES {
            return Err(BatchError::BufferLimit);
        }
        let general = self
            .optimizer
            .candidate(Variant::General)
            .unwrap()
            .execution_plan()
            .batch_runner(capacity, mode)?;
        let preferred = if self.preferred() == Variant::General {
            None
        } else {
            Some(
                self.optimizer
                    .candidate(self.preferred())
                    .unwrap()
                    .execution_plan()
                    .batch_runner(capacity, mode)?,
            )
        };
        Ok(PolicyBatchRunner {
            compiled: self,
            capacity,
            general,
            preferred,
            general_indices: Vec::with_capacity(capacity),
            preferred_indices: Vec::with_capacity(capacity),
            statuses: vec![None; capacity],
            output: vec![0.; capacity * self.policy.plan().outputs().len()],
        })
    }
}
pub struct PolicyBatchRunner<'a> {
    compiled: &'a CompiledPolicy,
    capacity: usize,
    general: BatchRunner,
    preferred: Option<BatchRunner>,
    general_indices: Vec<usize>,
    preferred_indices: Vec<usize>,
    statuses: Vec<Option<Result<Variant, PolicyRunError>>>,
    output: Vec<f64>,
}
fn copy_group(
    compiled: &CompiledPolicy,
    runner: &mut BatchRunner,
    rows: &[&[f64]],
    indices: &[usize],
    statuses: &mut [Option<Result<Variant, PolicyRunError>>],
    output: &mut [f64],
) -> Result<BatchStats, BatchError> {
    if indices.is_empty() {
        return Ok(BatchStats::default());
    }
    let group = runner.evaluate_gathered(rows, indices)?;
    let width = compiled.policy.plan().outputs().len();
    for (lane, &row) in indices.iter().enumerate() {
        let result = group.row(lane).expect("batch row");
        statuses[row] = Some(match result {
            Err(error) => Err(map_error(compiled, rows[row].len(), error)),
            Ok((variant, staged)) => validate_policy(compiled, staged).map(|()| {
                output[row * width..(row + 1) * width].copy_from_slice(&staged[..width]);
                variant
            }),
        });
    }
    Ok(group.stats)
}
impl PolicyBatchRunner<'_> {
    pub fn evaluate(
        &mut self,
        rows: &[&[f64]],
    ) -> Result<BatchOutput<'_, Variant, PolicyRunError>, BatchError> {
        if rows.is_empty() || rows.len() > self.capacity {
            return Err(BatchError::InvalidBatchSize);
        }
        self.general_indices.clear();
        self.preferred_indices.clear();
        let domain = self
            .compiled
            .optimizer
            .candidate(self.compiled.preferred())
            .unwrap()
            .domain();
        for (i, input) in rows.iter().enumerate() {
            if self.preferred.is_some()
                && domain.is_some_and(|d| {
                    d.len() == input.len() && input.iter().zip(d).all(|(&x, b)| b.contains(x))
                })
            {
                self.preferred_indices.push(i);
            } else {
                // Invalid or out-of-domain rows follow ordinary general
                // validation so they preserve the exact error identity.
                self.general_indices.push(i);
            }
        }
        let mut stats = copy_group(
            self.compiled,
            &mut self.general,
            rows,
            &self.general_indices,
            &mut self.statuses,
            &mut self.output,
        )?;
        if let Some(preferred) = &mut self.preferred {
            stats.add(copy_group(
                self.compiled,
                preferred,
                rows,
                &self.preferred_indices,
                &mut self.statuses,
                &mut self.output,
            )?);
        }
        let width = self.compiled.policy.plan().outputs().len();
        Ok(BatchOutput {
            statuses: &self.statuses[..rows.len()],
            values: &self.output[..rows.len() * width],
            width,
            stats,
        })
    }
}
impl CompiledPartition {
    /// Evaluate independent instances of the certified partition. This does
    /// not enforce inter-row transition contracts; use CompiledTransitions
    /// for each stateful sequence instead.
    pub fn batch_runner(
        &self,
        capacity: usize,
        mode: BatchMode,
    ) -> Result<PartitionBatchRunner<'_>, BatchError> {
        validate_capacity(capacity)?;
        let payload = self
            .regions()
            .iter()
            .map(|p| p.batch_values(capacity))
            .sum::<usize>()
            + capacity * self.output_count();
        if payload > MAX_BATCH_VALUES {
            return Err(BatchError::BufferLimit);
        }
        let regions = self
            .regions()
            .iter()
            .map(|p| p.batch_runner(capacity, mode))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(PartitionBatchRunner {
            compiled: self,
            capacity,
            regions,
            groups: self
                .regions()
                .iter()
                .map(|_| Vec::with_capacity(capacity))
                .collect(),
            statuses: vec![None; capacity],
            output: vec![0.; capacity * self.output_count()],
        })
    }
}
pub struct PartitionBatchRunner<'a> {
    compiled: &'a CompiledPartition,
    capacity: usize,
    regions: Vec<PolicyBatchRunner<'a>>,
    groups: Vec<Vec<usize>>,
    statuses: Vec<Option<Result<RegionSelection, PartitionRunError>>>,
    output: Vec<f64>,
}
impl PartitionBatchRunner<'_> {
    pub fn evaluate(
        &mut self,
        rows: &[&[f64]],
    ) -> Result<BatchOutput<'_, RegionSelection, PartitionRunError>, BatchError> {
        if rows.is_empty() || rows.len() > self.capacity {
            return Err(BatchError::InvalidBatchSize);
        }
        for group in &mut self.groups {
            group.clear();
        }
        for (i, row) in rows.iter().enumerate() {
            match self.compiled.select_region(row) {
                Ok(region) => self.groups[region].push(i),
                Err(error) => self.statuses[i] = Some(Err(error)),
            }
        }
        let width = self.compiled.output_count();
        let mut stats = BatchStats {
            rows: rows.len(),
            ..Default::default()
        };
        for (region, indices) in self.groups.iter().enumerate() {
            if indices.is_empty() {
                continue;
            }
            let subset: Vec<_> = indices.iter().map(|&i| rows[i]).collect();
            let batch = self.regions[region].evaluate(&subset)?;
            stats.scalar_evaluations += batch.stats.scalar_evaluations;
            stats.simd_pairs += batch.stats.simd_pairs;
            for (lane, &i) in indices.iter().enumerate() {
                self.statuses[i] = Some(match batch.row(lane).expect("group row") {
                    Err(error) => Err(PartitionRunError::Region { region, error }),
                    Ok((variant, out)) => {
                        self.output[i * width..(i + 1) * width].copy_from_slice(out);
                        Ok(RegionSelection { region, variant })
                    }
                });
            }
        }
        Ok(BatchOutput {
            statuses: &self.statuses[..rows.len()],
            values: &self.output[..rows.len() * width],
            width,
            stats,
        })
    }
}
