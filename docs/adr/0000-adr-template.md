# ADR-0000: ADR Template and Conventions

Status: Accepted

## Context

The project needs a consistent, lightweight format for recording
architectural decisions so future contributors can understand not only
what was decided but why, and what alternatives were rejected.

## Decision

Every ADR uses this structure:

```markdown
# ADR-000N: <Title>

Date: YYYY-MM-DD
Status: Proposed | Accepted | Superseded by ADR-00NN

## Context
The forces at play: requirements, constraints, risks.

## Decision
The decision, stated plainly and unambiguously.

## Alternatives considered
Each alternative and why it was not chosen.

## Consequences
Positive and negative consequences, follow-up requirements,
and what would cause this decision to be revisited.
```

## Consequences

- ADRs are written in English, reviewed like code, and never deleted.
- The index in `docs/adr/README.md` is updated with every new ADR.
