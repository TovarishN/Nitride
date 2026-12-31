# Declarative semantics vertical slice

Base: local semantic graph milestone dde5c0c. Open Brain unavailable;
current source and documentation are authoritative. Preserve primary checkout.

| Milestone | Acceptance |
|---|---|
| M1 | Authorable, versioned semantic profile with exact catalog signatures, finite representation declarations, operation intrinsic/capability declarations, source diagnostics and controller migration. |
| M2 | Custom capability vocabulary and operation membership; query directly on original graph terms, explicit derivative eligibility, reject mismatched profiles and unknown claims. |
| M3 | Author-named guarded transformations from a closed library of universally valid finite-f64 patterns. Validate exact operation/type preconditions, keep original terms, error order, dependencies and provenance; apply to numeric plan and C# emitter. |
| M4 | End-to-end examples and adversarial differential tests; document scope and reproduce measurements, verify affected crates and lint, commit locally. |

No arbitrary proof engine, untrusted host purity inference, user-supplied executable code,
or automatic inference of domain meaning. Custom capabilities are author assertions,
not mathematical proof. Preserve existing APIs and default optimizer behavior.

## Reports

- M1 passed: versioned .nsem profile with exact signatures, finite declarations,
  explicit arithmetic and differentiation contracts, profile-source diagnostics.
  Controller intrinsic registration now comes from its profile rather than
  Rust operation tables. Nine tests passed, including rejection of stale signatures,
  handler/arity mismatch, duplicate types and invalid smoothness declarations.
- M2 passed: author-defined tag vocabulary and membership on checked graph,
  direct query in original graph order, catalog revalidation, and derivative
  eligibility enforced on active dependency paths. Disabled operations still
  evaluate primally; independent/inactive partials proceed. Ten tests passed.
- M3 passed: named rewrite declarations bind exact operations to closed
  proof templates; original graph and all execution slots remain intact.
  Four rules reduce four computations to aliases in the test fixture,
  preserving bitwise results, trace flags, source provenance and failure
  order on signed-zero, extreme finite, and failing inputs. Eleven tests
  passed. Arbitrary equations and nominal-type-changing aliases are rejected.
- M4 passed: all seven templates exercised on typed angle/torque expressions.
  12 to 5 computation slots (58.3% fewer; no latency claim), 4,096 Rust
  differential cases, 4,096 C# cached/direct differential cases and matching
  first error node 30. A pre-existing direct C# self-comparison warning
  was fixed by emitting the identical operand instead. Both C# builds
  passed without warnings/errors; the 4,800-substep Gravity contract
  fixture passed with zero allocations. Profile revalidation includes
  unused declarations. 454 scoped Rust tests, zero failures or ignores;
  formatting and workspace all-target/all-feature Clippy passed (existing
  collapsible-if exception). [Guide and reproducible evidence](../../guides/declarative-semantics.md).
  No actual CAD kernel or full simulator integration, no arbitrary rewrite
  equations, no IDE support, and no push/merge/release.
