# Restricted access fixtures

Use synthetic data only. The fixture clock starts at Unix second 1, and tests advance it
explicitly across proof, session and grant expiry boundaries.

| Role | Fixture identity |
| --- | --- |
| Member | `00000000-0000-4000-8000-000000000001` |
| Other account | `00000000-0000-4000-8000-000000000002` |
| Operator | `fixture-operator` (separate from player identities) |

Use `fixture-public-pack` and `fixture-restricted-pack` in separate publication inventories.
Reuse `fixture-hidden-path`, `fixture-bearer-canary` and
`https://private.example.invalid/file?grant=fixture-grant-canary` as disclosure canaries.
URLs under `.invalid` are fixture values and are never contacted.
