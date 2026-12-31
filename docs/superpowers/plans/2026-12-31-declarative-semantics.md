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
