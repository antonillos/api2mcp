# API Import and MCP Testing Runbook

Use this runbook to test an API definition or Postman collection with `api2mcp`.

## Start by asking which API to test

Before running commands, ask the user or team:

> Which API do you want to test, and where is its OpenAPI definition or Postman collection? Is there a test environment and a specific operation you want to exercise?

Wait for the API/collection path and intended environment. Do not assume a particular API, collection filename, host, or operation. If the team has already specified these, proceed with those details.

## Choose where to store the test files

Before creating or copying any files, ask the user to choose one of the following in the agent's dialogue. Show the resolved absolute paths and offer cancellation.

- **Project** keeps the files under `<absolute-project-root>/.api2mcp`.
- **Global** keeps the files under `$XDG_CONFIG_HOME/api2mcp` when `XDG_CONFIG_HOME` is absolute, or `$HOME/.config/api2mcp` otherwise.

Wait for the choice. If the user cancels, end the setup without writing anything. This choice is made in the agent before starting the MCP server.

## Safety and preparation

- Use only the exact HTTPS test or staging API base URL approved for testing; do not infer a destination from a definition or collection.
- Keep collection exports, generated catalogs, credentials, and sensitive responses out of Git and reports.
- Keep private copies under the selected storage directory. The `tests/collections/` path remains ignored for older local runs.
- Import, the CLI `list` command, and catalog `validate` are local and do not call the REST API. HTTP requests happen only when an API tool is invoked. Start `serve` or request MCP protocol `tools/list` only after the user separately authorizes exposing the selected tools to the chosen client and API environment.
- Use environment variables or the configured secret store for credentials. Pass only a variable name with `--token-env NAME`; never ask for, inspect, echo, or place token values in command arguments, catalogs, logs, or reports. api2mcp may report whether a variable is available, not its value.

## Protect existing catalogs

Before deleting, moving, replacing, or cleaning a catalog, inventory references in known MCP clients, including relevant project-local and global configuration and other sources the user identifies. Check relative paths using the correct client working directory when known, and identify equivalent paths through symlinks where safe, without changing configuration. Report sources and scopes actually inspected, affected registrations and potential breakage, and coverage gaps including inaccessible locations, permission failures, and paths, working directories, or symlinks that cannot be resolved. Never claim an inventory is complete or that references are absent without sufficient verified coverage. Inspect only registration fields needed to identify references, not tokens, and do not call APIs. Obtain explicit authorization separately for each catalog mutation (deletion, move, replacement, or cleanup) and independently for each client registration change. Do not change client configuration by default or reroute registrations automatically; preserve the catalog and registrations until the user decides.

If global OpenCode JSON and JSONC coexist, leave both untouched and postpone registration, or consult OpenCode documentation and resolve the conflict under applicable policies with explicit authorization for each change. Do not infer precedence or bypass the refusal. Only after resolution, separately authorize `agent update opencode` for an existing local api2mcp registration, if needed.

## Identify the input

Record the user-provided values without copying secrets into this document:

- API or service name
- Definition path, either OpenAPI JSON/YAML or Postman Collection v2.1 JSON
- Test host/base URL
- Operation or tool to enable
- Authentication variable names, if needed

Use the approved definition in place, or ask separately before staging a reviewed copy under `definitions/NAME/` in the selected storage directory. Preserve relative references, keep the original file, and avoid overwriting existing files or writing through symbolic links. Check examples and collection variables for sensitive values before copying.

## Build and check the CLI

```sh
cargo build --locked
./target/debug/api2mcp --version
```

Alternatively, install the release binary with `./install.sh` and invoke `api2mcp` from `~/.local/bin`. The normal installer also distributes the canonical setup skill to OpenCode global skill discovery; if a different skill already exists, see the README's explicit update and conflict guidance. In the following commands, ensure that binary is on `PATH` or substitute its absolute path.

## Import the definition

Choose a new catalog path for each run because import will not overwrite an existing file.

Replace each placeholder below with the real value before running the commands. For a Postman collection:

```sh
api2mcp import /absolute/path/to/collection.json \
  --name <api-name> \
  --base-url '<approved-test-base-url>' \
  --allow <authorized-get-tool-id> \
  --scope project --project-root /absolute/path/to/project
```

For global storage, replace `--scope project --project-root /absolute/path/to/project` with `--scope global`. Record the absolute catalog path printed by import and use it in the remaining steps.

For OpenAPI, use the JSON or YAML definition path in place of the collection path. Omit `--base-url` only when the definition already declares the exact approved HTTPS test host. Use repeatable `--allow` only for user-authorized GET operation IDs; do not enable writes or assume a GET is harmless. If an ID is unknown, omit `--allow`, inspect the local catalog with `api2mcp list`, get the user's explicit decision, then use `api2mcp configure --config ABSOLUTE_CATALOG_PATH --allow ID` only for approved GET IDs.

Inspect the actual exit status, imported/skipped summary, and every diagnostic; do not assume success from the command output alone. A complete import exits with code `0`. A partial import exits with code `3` and may already have written the catalog. A fatal error exits with code `1`. Before retrying, verify whether the destination catalog exists and understand the diagnostic; never retry blindly or overwrite.

## Inspect and validate

```sh
api2mcp list --config "/absolute/path/to/storage/catalogs/<api-name>.yaml"
api2mcp validate --config "/absolute/path/to/storage/catalogs/<api-name>.yaml"
```

The REST target is `connection.url` in the generated catalog. The `--base-url` import option sets this value. Review it before any server start; use separate catalogs for separate environments. The CLI `list` and `validate` commands do not call REST. The MCP client configuration points to the catalog; it does not set the REST target.

Confirm the selected tool IDs, methods, paths, query schemas, and destination host. Confirm that only intended operations are enabled. Resolve unsupported or ambiguous parameters before calling tools.

## Exercise through MCP

Only if the user separately authorizes exposing the selected tools to the chosen client and approved test host, start the server using the generated catalog. Otherwise stop after local inspection and validation; do not start `serve`, request `tools/list`, or invoke API tools.

```sh
api2mcp serve --config "/absolute/path/to/storage/catalogs/<api-name>.yaml"
```

For OpenCode v2, configure a local stdio server only with the user's explicit approval. If both global `opencode.json` and `opencode.jsonc` exist, stop and require an explicit safe resolution; do not assume precedence or use this snippet to bypass the installer refusal or any recovery instructions. Replace both absolute paths with paths on your machine. The client starts the process, so do not start a separate process for this configuration.

```json
{
  "mcp": {
    "servers": {
      "api2mcp-test": {
        "type": "local",
        "command": [
          "/absolute/path/to/api2mcp",
          "serve",
          "--config",
          "/absolute/path/to/catalog.yaml"
        ]
      }
    }
  }
}
```

With an MCP client:

1. Initialize the session and inspect `tools/list`.
2. Confirm only selected operations are exposed.
3. Call the intended read-only operation with test data.
4. Check `structuredContent` and the JSON text content, including `ok`, `status`, and `data` or `error`. A 204 response should have `status: 204` and `data: null`.
5. For repeated query parameters, confirm the tool schema accepts an array and the request sends one query pair per array element.

For POST, PUT, PATCH and DELETE, inspect the pending `confirmation` in `structuredContent`. Verify that the mock log stays empty until you call `confirmation.tool` with the returned token and `confirm: true`. Use a fresh pending token to test `confirm: false`, and verify `isError: true` and no additional request in the mock log. Use disposable test data.

## Report the result

Include the CLI version, input format, imported/skipped counts, catalog validation result, enabled tool IDs, test environment, and sanitized outcome. Exclude credentials, private collection contents, personal data, and full sensitive API responses.

Record any unsupported features or skipped operations with their diagnostic so the collection or importer can be adjusted.