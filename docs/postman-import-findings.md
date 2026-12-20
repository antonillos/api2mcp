# api2mcp — Findings verification after 0.1.0 (2026.12.19.15.17)

Re-verification of every finding from `docs/postman-import-findings.md` against the
new binary (commit `88b2e64` "improve catalog imports and auth guidance").
All api2mcp interaction below went through MCP tool calls; CLI invocations are
marked as CLI.

## Fixed in this release

1. **`--token-env` vs `--config`** — PARTIALLY ADDRESSED. The CLI conflict remains
   (verify: `error: unexpected argument '--token-env'`), but the README now documents
   the catalog path explicitly: set `connection.headers.Authorization` and put the token
   in the server process environment, including the note that `--token-env` does not
   apply to catalogs. The knowledge gap is closed in docs; the ergonomic gap stays open.

2. **No token refresh flow** — ADDRESSED WITH GUIDANCE (not automation). The README
   now documents that on token expiry you renew the env and restart the MCP server or
   client. Verified live: after renewing `ITX_USER_TOKEN_PRE`, calls returned 200 again
   with no catalog changes needed (the env ref is read per request in the fresh server).
   A hands-off refresh (`--credential-cmd` or equivalent) remains a future suggestion.

3. **Import summary: requests vs operations** — FIXED. Fresh import reports both:
   `Imported 68 of 68, 0 skipped` plus `Discovered 68 operations from 68 Postman
   requests` (CLI). Partial case also correct: `Imported 1 of 2, 1 skipped`,
   `Discovered 1 operations from 2 Postman requests`, exit 3 preserved.

4. **Trailing punctuation in sanitized IDs** — FIXED. New imports trim trailing
   `.`/`-`/`_` (`Good one.` → `Good-one`; earlier `...IDs-names.` is gone). Existing
   catalog IDs are preserved on update — verified unchanged behavior on the untouched
   `information-service.yaml` (old-style IDs still listed there).

5. **Long generated IDs** — FIXED, with a trade-off. New IDs are capped at 48 chars
   using a stable FNV-1a hash suffix: `Account.Creates-all-associated--b722fe9fe03170f8`.
   Re-imports reproduce identical IDs (deterministic, verified by diffing two imports
   of the same collection). Collision-proofing beats readability here, and folder
   prefixes still show provenance. The YAML is uglier for long names; the
   documentation notes existing IDs are preserved across updates, which is the
   important invariant.

6. **Wrong-by-default base URL** — ADDRESSED IN DOCS. The README's Postman section
   now instructs to confirm the deployment and pass `--base-url` for the reviewed
   environment before import. The environment-choice question stayed manual in our
   run; the catalog-level override remains the mechanism.

7. **Gateway 401 indistinguishable from app 401** — FIXED. A wrong-audience token
   against the internal PRE gateway now returns, through structured confirmation:
   `API returned 401 Unauthorized. If your token has expired, renew it and restart the
   api2mcp server (or restart its MCP client).` with `status: 401` — no more generic
   `non-success status`. Diagnosis went from JWT-decoding forensics to reading one line.

8. **Code Mode bridge auto-declining elicitation** — ADDRESSED IN DOCS. The README now
   documents `API2MCP_CONFIRMATION=structured` for form-less bridges, including local
   and remote registration variants. Live verification with the env var set: the
   `confirm_request` tool appears, the pending confirmation object is returned on POST
   calls, confirmed calls execute (both endpoints 200 with real data), declined calls
   error with `Request not confirmed` and zero HTTP traffic. Documentation plus the
   earlier feature closes the client-class gap; bridge-side elicitation support is
   still the long-term fix on the OpenCode side at the time of this investigation.
   Current api2mcp uses structured confirmation for all clients without this setting.

## Regression checks (all green)

- Complete import (68/68, 3/3, 2/2 by collection), partial import exit code 3, fatal
  error exit 1 behaviors all unchanged.
- E2E against the PRE/internal gateway via pure MCP calls: `structuredContent`
  shape, `ok/status/data/pagination`, verbatim body mapping, single-use 60 s tokens.
- Deterministic IDs across re-imports.
- Old catalogs (pre-existing IDs) remain valid and unaffected.

## Remaining suggestions (new/updated)

- Accept `--token-env` with `--config` (single-API catalog ergonomics) — open.
- Credential refresh automation — open.
- Optional `WWW-Authenticate` detail passthrough to complement the new 401 message —
  optional polish, the current message already guides correctly.

## Storage scope adoption (setup skill)

After the release introduced managed storage (XDG), the active installation was migrated
from the ad-hoc `tests/collections/` scaffolding to the documented mechanism:

- Chosen scope: **Global** (`$HOME/.config/api2mcp/catalogs/quality-search.yaml`) —
  available to any project/session, outside every repo.
- Import via `--scope global` (same catalog content, schema checks, and the new ID
  scheme: `Get-general-quality-plans-aggre-a4a21e8c9f2101b5`).
- `connection.headers` auth ref and PRE-INTERNAL base URL reapplied to the new catalog,
  both tools enabled, `validate` green, OpenCode re-registered against the global path,
  live 200 through structured confirmation re-verified.
- `tests/collections/` removed; `.api2mcp/` stays git-ignored for future project-scope
  catalogs.
- Note for the runbook: with scopes in place, the old
  `mkdir -p tests/collections` + `--output` pattern is obsolete; the runbook text still
  references it and should be updated to the `--scope` flow (small doc gap, not a bug).
