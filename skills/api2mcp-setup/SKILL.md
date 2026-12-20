---
name: api2mcp-setup
description: Safely import a trusted local API definition into an api2mcp catalog and, only with separate authorization, register it with an MCP client.
---

# Set up api2mcp

## Skill availability

The canonical source is `skills/api2mcp-setup/SKILL.md` in the api2mcp repository. The project-local `opencode.json` exposes `./skills` when a session is rooted at that checkout. The normal `./install.sh` also installs this file into OpenCode global skill discovery under `$XDG_CONFIG_HOME/opencode/skills/api2mcp-setup` when `XDG_CONFIG_HOME` is absolute, or `$HOME/.config/opencode/skills/api2mcp-setup` otherwise. This does not edit global `opencode.json` or `opencode.jsonc` and does not require the OpenCode executable.

Each installation refreshes `SKILL.md` from the checkout when its contents differ. An identical copy and other files in the skill directory are left unchanged. The installer refuses symlinked path components.

## Confirm inputs and permissions

1. Confirm the trusted local OpenAPI 3.x JSON/YAML or Postman Collection v2.1 path, catalog name, exact REST base URL for each requested environment, and the operation IDs the user authorizes in each environment. Ask for missing information; never guess an environment, operation, or credential.
2. Use the original local definition path for import. Do not copy or stage the definition unless the user separately approves a reviewed copy. Keep private definitions and catalogs out of Git.
3. Before writing any files, use the available user dialogue to offer **Project**, **Global**, and **Cancel**. Show the absolute storage directory and resulting `catalogs/NAME.yaml` path for each available scope. Project uses `.api2mcp` under the confirmed absolute project root. Global uses `$XDG_CONFIG_HOME/api2mcp` when `XDG_CONFIG_HOME` is absolute, or `$HOME/.config/api2mcp` otherwise. If dialogue is unavailable, ask in chat and wait. Cancellation ends setup without writing.
4. Before writing inside a Git repository, verify that the destination is ignored and untracked. If not, ask the user to arrange exclusion or choose a path outside the repository; do not edit ignore rules. Avoid overwriting files or writing through symbolic links. Ask separately before staging a reviewed definition copy under `definitions/NAME/`; skip files that contain secrets. Keep private definitions and catalogs in user-controlled storage with restrictive permissions. Preserve existing ownership and modes; ask before changing permissions and never broaden access automatically.
5. Never ask for credential values. Keep them in an environment variable or the macOS Keychain, not in command arguments, catalogs, URLs, definitions, logs, or reports. Pass only a variable name, such as `--token-env API_TOKEN`; do not inspect, echo, or print its value. api2mcp may report whether the variable is available, but not its value.
6. Treat storage, client registration, and REST access as separate decisions. Get the user's explicit approval before changing client configuration, starting a server, exposing tools, or making any API call.

## Protect existing catalog references

Before deleting, moving, replacing, or cleaning a catalog, inventory references in known MCP clients, including relevant project-local and global configuration and other sources the user identifies. Check relative paths using the correct client working directory when known, and identify equivalent paths through symlinks where safe, without changing configuration. Report sources and scopes actually inspected, affected registrations and potential breakage, and coverage gaps including inaccessible locations, permission failures, and paths, working directories, or symlinks that cannot be resolved. Never claim an inventory is complete or that references are absent without sufficient verified coverage. Inspect only registration fields needed to identify references, not tokens, and do not call APIs. Obtain explicit authorization separately for each catalog mutation (deletion, move, replacement, or cleanup) and independently for each client registration change. Do not change client configuration by default or reroute registrations automatically; preserve the catalog and registrations until the user decides.

## Import the original local definition

Use the original YAML/JSON at its existing absolute path; import does not require the OpenCode executable. Do not run `opencode --version` or make its presence a prerequisite for importing or registering an api2mcp catalog.

For OpenAPI Path Items, Parameters and Request Bodies, api2mcp resolves same-document JSON Pointer `$ref` values such as `#/components/parameters/Limit`. References to other files or URLs are rejected in those positions. If import reports an external reference, ask for a reviewed self-contained definition before retrying.

After the user has chosen Project or Global storage, run exactly one matching import command. Use the exact user-approved HTTPS REST base URL; do not infer a production/staging destination from the definition. Omit `--base-url` only when the local definition already declares the exact approved HTTPS destination. For authenticated catalogs, ensure the resulting base URL is HTTPS.

```sh
api2mcp import /absolute/path/to/original.yaml --name NAME \
  --scope project --project-root /absolute/path/to/project \
  --base-url https://approved.example/api \
  --allow getPet \
  --token-env API_TOKEN
```

Use `--scope global` instead of `--scope project --project-root ...` for Global storage. Omit `--token-env` when authentication is not needed. `--token-env` takes only the environment variable name, never the secret value.

Use repeatable `--allow ID` only for exact operations the user approved. Apply least privilege and expose only explicitly authorized operations; do not enable writes without explicit authorization or assume that a GET is harmless. When the installation request limits access to GET operations, expose only the explicitly authorized GET operations. If IDs are unknown or unapproved, omit all `--allow` flags: imported operations remain disabled. Inspect them locally with `api2mcp list`, get the user's decision, then select only approved IDs with `api2mcp configure --config ABSOLUTE_CATALOG_PATH --allow ID`.

## Configure PRE and PRO in one catalog

When PRE and PRO share the same API definition, import one catalog and configure both under `environments`. Use one MCP registration for that catalog. Use lowercase environment names such as `pre` and `pro`, so tools are exposed as `pre.getStatus` and `pro.getStatus`.

Review each base URL and put the credential references inside its environment block. For bearer credentials, use `headers.Authorization: Bearer {env:VARIABLE}` inside that block. Set the global tool selection to the union of operations authorized for any environment. Start each environment with `allow: []` until the user approves its operations. Set the approved list with `api2mcp configure --config ABSOLUTE_CATALOG_PATH --env ENV --allow ID` and repeat `--allow` for additional IDs. Use `--env ENV --none` to clear that environment. Inspect its effective selection with `api2mcp list --config ABSOLUTE_CATALOG_PATH --env ENV`. If every environment has an empty effective selection, wait for the user to approve an operation before validating for registration. Validate the catalog before registering it or changing an existing registration. Keep existing registrations until the user authorizes the specific change.

## Check diagnostics and inspect locally

Never infer success from a printed catalog path or a command that appears to have run. Check the actual exit status, imported/skipped summary, and every diagnostic. Exit `0` means a complete import; exit `3` means a partial import and the catalog may already exist; exit `1` means a fatal error. Before retrying, verify whether the destination catalog was written and understand the diagnostic. Do not blindly retry or overwrite.

For a skipped OpenAPI operation, use the HTTP method and one-based path number to locate it in the definition. Path numbers follow lexicographic order of the `paths` keys.

Use the absolute catalog path from the import result:

```sh
api2mcp list --config /absolute/path/to/catalog.yaml
api2mcp validate --config /absolute/path/to/catalog.yaml
```

The CLI `list` and `validate` commands read local files and do not call the REST API. The `--token-env` availability message reports whether the variable is defined. Use `validate` to check local credential loading. Only a live request can test service access. Review the selected IDs, methods, paths, and each approved environment URL or the single `connection.url`; stop and ask if anything differs from the user's approved scope.

Do not start `api2mcp serve` or request MCP protocol `tools/list` unless the user separately authorizes exposing the selected tools to the chosen client and API environment. Do not invoke an API tool without explicit authorization for that operation and destination. MCP confirmation governs individual API calls; it does not replace the user's authorization to configure or connect the server.

When reporting timings for an authorized REST tool call, label `_meta.elapsed_ms` as api2mcp HTTP time. For a local failure, read `structuredContent.elapsed_ms`. It covers the HTTP attempt through response processing. Label timings measured by the MCP client as MCP round-trip time. Report each separately when available and mark missing or null measurements as unavailable. Never estimate one from the other.

api2mcp uses structured confirmations. When a tool returns a pending `confirmation` in `structuredContent`, display its message and ask the user to choose **Confirm** or **Cancel**. Include **Confirm always** only if `allowAlways` is true. Explain that this permits future calls with any arguments for this catalog, profile, listener, operation, method, base URL and route. Wait for the user's explicit choice. Call `confirmation.tool` with its token and `confirm: true` for one call or `confirm: false` for cancellation. Add `always: true` only for an explicit **Confirm always** choice together with `confirm: true`. Never infer permanent approval from a previous confirmation or setup permission. Use `api2mcp approvals list` to inspect saved approvals and `api2mcp approvals revoke APPROVAL_ID` to remove a specific approval at the user's request.

## Optional client registration

Only after the catalog has been reviewed and the user explicitly approves the client configuration change, ask which client to register. `api2mcp agent install CLIENT --config ABSOLUTE_CATALOG_PATH --name NAME` uses the current `api2mcp` executable; it does not invoke or require the `opencode` executable. Do not block this command on an `opencode` binary check.

For an OpenCode install, use `--env-alias CATALOG_VAR=OPENCODE_VAR` when the user confirms that a catalog variable should take its value from a differently named variable in OpenCode. Pass only names. Omit aliases for variables that use the same name. An update preserves the existing mappings.

For a new OpenCode or Codex registration, suggest `a2m-<catalog-name>` if the user has not supplied a registration name. Use the user's explicit name when provided. Keep existing registration names and avoid automatic renames or migrations.

Use `agent install` for a new registration. Use `agent update opencode` when the named local api2mcp OpenCode registration already exists and its executable, catalog path, or generated environment references need refreshing; update does not create registrations and is not supported for Codex. The old `install --update` form is not supported. Use `--print` to preview a registration without writing, but do not use it to bypass a configuration conflict or approval.

For example, after approval:

```sh
api2mcp agent install opencode --config /absolute/path/to/catalog.yaml --name NAME
```

Before running an approved OpenCode install or update, check whether both global files exist under `$XDG_CONFIG_HOME/opencode` (or `~/.config/opencode` when `XDG_CONFIG_HOME` is unset or empty). If exactly one exists, use the approved command without a file flag. If both are absent, only install can create a registration.

If both exist, use the host's native interactive question or dialogue tool to ask which file to use for the registration change. Present three choices: the exact absolute path to `opencode.json`, the exact absolute path to `opencode.jsonc`, and **Cancel**. Explain that only the selected file will be edited. If the host has no native dialogue tool, present the same choices in chat. Wait for the user's explicit choice. Cancel or no answer means make no configuration changes. Do not infer precedence or choose a default.

When the user selects a file, run `api2mcp agent install opencode --config ABSOLUTE_CATALOG_PATH --name NAME --opencode-file json` for `opencode.json` or pass `--opencode-file jsonc` for `opencode.jsonc`. If the selected file disappears, the name exists in the other file, or either configuration cannot be validated, report the error and wait for the user before proposing any further change. For an approved update, run `api2mcp agent update opencode --config ABSOLUTE_CATALOG_PATH --name NAME --opencode-file json` or use `--opencode-file jsonc` for the chosen file. The named local api2mcp registration must already exist in that file and be absent from the other. If both files contain the name, report the ambiguity and leave both files untouched.

To remove an existing local api2mcp registration, obtain explicit authorization for the exact name and run `api2mcp agent remove opencode --name NAME`. The command searches both global configuration files and edits only the file containing the unique named api2mcp entry. It rejects missing, ambiguous and foreign entries and leaves the catalog intact.

After an authorized registration, explain how the chosen client reloads its configuration. Do not start the server or test API access unless the user has separately authorized that step.
