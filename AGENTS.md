# Project guidelines

Keep tests in separate files by default. Keep a test next to production code
only when that placement has a concrete benefit.

Keep MCP responses compact. Return bounded diagnostics and summaries by
default, and paginate longer diagnostic output when available.

## Quality checks

For Rust changes, run Cargo MCP `cargo_verify` with `locked`, `deny_warnings`,
`all_targets` and `crap` enabled. Check the CRAP gate result explicitly.
Keep the threshold at 8 and never increase the warning budget in
`tools/crap/baseline.json`. Address regressions through smaller functions
and tests that cover real behavior.

For dependency changes, run `cargo_deny` with bans and sources checks
and `cargo_audit`. Treat advisory warnings as failures, as CI does.

Delegate all refactoring, routine verification and report collection to
subagents. Prefer GPT-6.2 Sol with low effort for bounded changes and
checks. Request concise findings and avoid repeating full logs. Reserve
the coordinating agent for integration and decisions about failures.

## Cargo MCP calls

Pass the absolute checkout or worktree path as `directory` on each project
operation. Select a different checkout by passing a different `directory`
on the next call. Use `manifest_path` for a specific manifest when needed.
The server must be launched with a `--root` that covers the directory.

After creating or attaching a Git worktree, use its absolute path as
`directory`. For a worktree outside the registered roots, follow the
[Cargo MCP skill's worktree procedure](https://github.com/antonillos/cargo-mcp/blob/4c9d4a0a1e12c4d79056be58beab3cfc246b390c/skills/cargo-mcp/SKILL.md#git-worktrees).

# Model selection for api2mcp

End every iteration, including handoffs and blocked work, with a recommendation
for the next concrete task. Name the model and reasoning effort, explain why
in one sentence, and say whether to keep or switch the current setting when
known. Use the user's language. A recommendation does not change the setting.

Use these project defaults unless the user specifies otherwise. Reassess the
next task by risk and complexity, even within a phase.

| Phase or task | Model | Effort |
| --- | --- | --- |
| 1. MCP core, operation selection and API isolation | GPT-6.3 Astra | Medium |
| 2. JSON diagnostics and summaries | GPT-6.2 Sol | Light |
| 3. Concurrency, request lifecycle and cancellation | GPT-6.3 Astra | Light |
| 4. Routine API operations | GPT-6.2 Sol | Light |
| 5. Testing and CI | GPT-6.2 Sol | Light |
| 6. Dependency operations | GPT-6.2 Sol | Light |
| 7. Security and policy checks | GPT-6.3 Astra | Light |
| 8. Documentation and distribution | GPT-6.2 Sol | Light |
| Full project review | GPT-6.3 Astra | Light |
