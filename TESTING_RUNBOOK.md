# API Import and MCP Testing Runbook

Use this runbook to test an API definition or Postman collection with `api2mcp`.

## Start by asking which API to test

Before running commands, ask the user or team:

> Which API do you want to test, and where is its OpenAPI definition or Postman collection? Is there a test environment and a specific operation you want to exercise?

Wait for the API/collection path and intended environment. Do not assume a particular API, collection filename, host, or operation. If the team has already specified these, proceed with those details.

## Safety and preparation

- Use a test or staging API host approved for testing.
- Keep collection exports, generated catalogs, credentials, and sensitive responses out of Git and reports.
- Store local collection files and catalogs under `tests/collections/`, which is ignored by Git.
- Do not call the API during import or catalog validation. HTTP requests happen only when an MCP tool is called.
- Use environment variables or the configured secret store for credentials. Do not place tokens in command arguments, catalogs, logs, or reports.

## Identify the input

Record the user-provided values without copying secrets into this document:

- API or service name
- Definition path, either OpenAPI JSON/YAML or Postman Collection v2.1 JSON
- Test host/base URL
- Operation or tool to enable
- Authentication variable names, if needed

For a private collection, copy it into the local ignored directory:

```sh
mkdir -p tests/collections
```

## Build and check the CLI

```sh
cargo build --locked
./target/debug/api2mcp --version
```

Alternatively, install the release binary with `./install.sh` and invoke `api2mcp` from `~/.local/bin`. In the following commands, ensure that binary is on `PATH` or substitute its absolute path.

## Import the definition

Choose a new catalog path for each run because import will not overwrite an existing file.

Replace each placeholder below with the real value before running the commands. For a Postman collection:

```sh
api2mcp import tests/collections/<collection>.json \
  --name <api-name> \
  --base-url '<approved-test-base-url>' \
  --allow <tool-id> \
  --output tests/collections/<api-name>.yaml
```

For OpenAPI, use the JSON or YAML definition path in place of the collection path. Omit `--base-url` when the definition already points at the approved test host. Use the actual tool ID discovered from the import summary or catalog. If the ID is unknown, import without `--allow`, inspect the tools, then enable the intended operation with `configure`.

Import summaries should report how many operations were imported and skipped. A complete import exits with code `0`. A partial import exits with code `3`. A fatal error exits with code `1`.

## Inspect and validate

```sh
api2mcp list --config tests/collections/<api-name>.yaml
api2mcp validate --config tests/collections/<api-name>.yaml
```

The REST target is `connection.url` in the generated catalog. The `--base-url` import option sets this value. Review it before starting the server and use separate catalogs for separate environments. The MCP client configuration points to the catalog; it does not set the REST target.

Confirm the selected tool IDs, methods, paths, query schemas, and destination host. Confirm that only intended operations are enabled. Resolve unsupported or ambiguous parameters before calling tools.

## Exercise through MCP

Start the server using the generated catalog:

```sh
api2mcp serve --config tests/collections/<api-name>.yaml
```

For OpenCode v2, configure a local stdio server in `opencode.json`. Replace both absolute paths with paths on your machine. The client starts the process, so do not start a separate process for this configuration.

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

For POST, PUT, PATCH and DELETE, use a client that supports MCP form elicitation. Confirm the request in the client. Check that declining or failing to answer produces `isError: true` and no request in the mock log. Use disposable test data.

## Report the result

Include the CLI version, input format, imported/skipped counts, catalog validation result, enabled tool IDs, test environment, and sanitized outcome. Exclude credentials, private collection contents, personal data, and full sensitive API responses.

Record any unsupported features or skipped operations with their diagnostic so the collection or importer can be adjusted.