# api2mcp

<img src="api2mcp-icon.png" alt="api2mcp icon" width="96">

Run selected REST operations as MCP tools over stdio or Streamable HTTP using the Rust MCP SDK (rmcp). Use trusted definitions and review the selected operations, destination and response data before connecting a client. The CLI `import`, `list`, `configure`, and `validate` commands operate locally and do not call REST. Start `serve` or request MCP protocol `tools/list` only after the user explicitly authorizes exposing the selected tools to the approved API environment; invoke an API tool only with authorization for that operation and destination.

## Install from source

On macOS or Linux, copy or clone the repository to the target machine. Install current stable Rust with Cargo and a C toolchain. On macOS, install the Xcode Command Line Tools. On Linux, install pkg-config and the OpenSSL development headers.

```sh
./install.sh
"$HOME/.local/bin/api2mcp" --version
```

`api2mcp --version` (or `-V`) prints the package version and UTC build time, for example `api2mcp 0.1.0 (2026.12.15.16.45)`.

Run the script as your regular user. It builds a release binary using `Cargo.lock` and installs it in `~/.local/bin`. Add that directory to your `PATH` to run `api2mcp` by name. To choose another destination, run `INSTALL_DIR="$HOME/bin" ./install.sh`. Rerunning the script replaces the installed binary.

The normal installation also copies the canonical `skills/api2mcp-setup/SKILL.md` into OpenCode global skill discovery: `$XDG_CONFIG_HOME/opencode/skills/api2mcp-setup/SKILL.md` when `XDG_CONFIG_HOME` is absolute, otherwise `$HOME/.config/opencode/skills/api2mcp-setup/SKILL.md`. It never invokes the `opencode` executable or edits global `opencode.json`/`opencode.jsonc`.

Each installation refreshes the installed `SKILL.md` from the checkout when its contents differ. The installer leaves an identical copy and other files in the skill directory untouched. It refuses symlinked path components and invalid destination file types before Cargo builds.

The binary and skill are published separately. If an error or HUP, INT, or TERM interrupts installation, inspect both destinations and the reported recovery files before retrying. An identical executable binary is left unchanged on retry. A retained binary backup or marker blocks replacing a different binary. A retained skill marker blocks changes to the skill until you inspect the destination and resolve the marker. An interruption can leave an empty skill directory that you can keep. The next install can add the skill after you resolve the marker.

The skill installer uses the `.api2mcp-setup.lock` directory under the selected OpenCode skills root. An interruption immediately after creating the lock, before its cleanup handler is installed, can leave it behind. A later install refuses to proceed and reports the lock path. Verify that no api2mcp installer is still running before manually removing a confirmed stale lock; never remove a lock belonging to an active installer. Then inspect the destinations and recovery files before retrying.

The installer rechecks destinations before replacement and rejects symlinks, but does not coordinate with external editors; a concurrent change between the check and publication can still be overwritten. Avoid concurrent changes during installation and recovery.

## Protect catalog references

Before deleting, moving, replacing, or cleaning a catalog, inventory references in known MCP clients, including relevant project-local and global configuration and other sources the user identifies. Check relative paths using the correct client working directory when known, and identify equivalent paths through symlinks where safe, without changing configuration. Report sources and scopes actually inspected, affected registrations and potential breakage, and coverage gaps including inaccessible locations, permission failures, and paths, working directories, or symlinks that cannot be resolved. Never claim an inventory is complete or that references are absent without sufficient verified coverage. Inspect only registration fields needed to identify references, not tokens, and do not call APIs. Obtain explicit authorization separately for each catalog mutation (deletion, move, replacement, or cleanup) and independently for each client registration change. Do not change client configuration by default or reroute registrations automatically; preserve the catalog and registrations until the user decides.

If both global OpenCode files coexist, inspect both when inventorying catalog references. Use an explicit file choice for installation or update when both files coexist.

## Register a catalog with an agent

After creating a catalog, register it with OpenCode or Codex:

```sh
api2mcp agent install opencode --config /absolute/path/to/catalog.yaml --name my-api
api2mcp agent install codex --config /absolute/path/to/catalog.yaml --name my-api
```

The catalog must already exist. The registration uses the current `api2mcp` executable with `serve --config` and the absolute catalog path; it does not invoke or require the `opencode` executable. Registration changes global client configuration, so obtain separate user approval. The default name is `api2mcp`. Each catalog supplies the REST destination and selected operations. Use `agent install` for a new registration and `agent update opencode` for an existing local api2mcp registration to refresh its executable, catalog path, or generated environment references.

OpenCode registration adds the named server under `mcp.servers` in the global OpenCode V2 configuration (`$XDG_CONFIG_HOME/opencode` or `~/.config/opencode`). With no explicit file choice, it creates `opencode.json` if neither exists, edits the only existing file if there is one, and requires a choice if both exist. The bundled setup skill asks which absolute path to use and offers Cancel. For a CLI install, pass `--opencode-file json` or `--opencode-file jsonc` after choosing the existing file. Install preserves unrelated settings and comments. For local OpenCode registrations, it generates an `environment` entry such as `"USER_TOKEN": "{env:USER_TOKEN}"` for each bearer variable referenced by the catalog. The OpenCode process must have the variables available when it launches the MCP server. To use a different name from the one in the catalog, pass `--env-alias CATALOG_VAR=OPENCODE_VAR` to `agent install opencode`. For example, `--env-alias PIPE_SERVICE_PRE_TOKEN=ITX_USER_TOKEN_PRE` generates `"PIPE_SERVICE_PRE_TOKEN": "{env:ITX_USER_TOKEN_PRE}"`. Repeat the option for each alias. Aliases change only the OpenCode registration. The catalog and the original OpenAPI or Postman definition are preserved. Variables without an alias keep the same name on both sides. Use `--print` to preview the generated registration. `agent update opencode` preserves existing aliases and adds self-references only for missing catalog variables. With an explicit choice it checks both files before publishing and refuses to write if the registration name is already present in the other file.

Running the same install again leaves the file unchanged. A different command for the same name is a conflict. To change the command of an existing local `api2mcp` registration in OpenCode, use the separate update command:

```sh
api2mcp agent update opencode --config /absolute/path/to/catalog.yaml --name my-api
```

If both global files exist, pass `--opencode-file json` or `--opencode-file jsonc` to select the file holding the existing registration. Update rejects a name found in both files. Update requires the named registration to exist in the selected file. It updates the executable and catalog path in the `command` array and adds any missing environment references required by the catalog. It preserves existing environment mappings, other server settings, unrelated configuration, formatting and JSONC comments. It rejects missing registrations, remote servers and commands belonging to another program. The old `install ... --update` option is not supported. Codex install behavior is unchanged: it only creates a missing configuration file, and `agent update codex` reports that update is supported only for OpenCode.

Remove an existing local api2mcp registration from global OpenCode configuration with `api2mcp agent remove opencode --name my-api`. Removal requires approval for the named registration and does not require the catalog to exist. It searches both global files, removes the entry only when the name occurs in exactly one file and belongs to api2mcp, and leaves the catalog and unrelated settings intact. A missing, ambiguous or foreign entry leaves both configuration files untouched.

Install, update and remove serialize through a shared `.api2mcp-install.lock` file in the OpenCode configuration directory. The installer resolves symlinked ancestors once, but rejects a symlink at the `opencode` directory, configuration file, or lock file. It rechecks the selected file and its contents before atomic publication, and on Unix checks that the lock path still names the locked inode. These checks are not a guarantee against concurrent path substitution, and the lock does not coordinate with external editors.

Use `--print` to generate the configuration without writing any files. For example, to prepare a registration for an existing OpenCode v2 configuration, run the following command.

```sh
api2mcp agent install opencode \
  --config /absolute/path/to/catalog.yaml --name my-api --print
```

Merge the printed server entry into `mcp.servers` for OpenCode v2 only after the user has approved the target configuration. For Codex, add the printed TOML table only with the user's approval. Choose a name that is unused in the client. Close the client before editing its configuration to reduce the chance of concurrent changes. If both global OpenCode files exist, use the approved `--opencode-file` choice for the install.

OpenCode V2 watches configuration changes; use `/reload` if you need to force a reload. For Codex, start a new session to load the registration. api2mcp advertises its icon in the MCP initialization response for clients that display server icons.

## Create a tool catalog

Build with `cargo build`. Run these commands from the repository root.

```sh
catalog="$PWD/.api2mcp/catalogs/monitoring.yaml"
target/debug/api2mcp import examples/collection.json --name monitoring \
  --scope project --project-root "$PWD"
target/debug/api2mcp list --config "$catalog"
target/debug/api2mcp configure --config "$catalog" --allow health
target/debug/api2mcp validate --config "$catalog"
target/debug/api2mcp serve --config "$catalog"
```

Import creates a new file and refuses to overwrite an existing one. Use `--base-url URL` to override the REST destination. The catalog records a path to the definition, which may be relative to the catalog when the definition is in its subtree. Review the paths before sharing it.

Supported operations start disabled. Repeat `--allow ID` during import or configuration for automation. Run `configure --config "$catalog"` without selection flags for a numbered interactive selection. Enter a comma-separated list to replace the entire selection, or press Enter to cancel. Use `--none` to disable everything. Configuration rewrites the catalog and discards YAML comments. Restart the server after edits.

### Choose managed storage

The canonical [api2mcp setup skill](skills/api2mcp-setup/SKILL.md) is bundled in this repository. When an OpenCode session is rooted at this checkout, the project-local `opencode.json` exposes `./skills`; invoke `@api2mcp-setup` before importing. The standard `./install.sh` also installs this same source into global skill discovery, so another session outside the checkout can load it without a separate skill repository. Neither the project-local source nor global skill installation edits the global OpenCode JSON configuration.

```sh
api2mcp import /absolute/path/to/definition.json --name monitoring \
  --scope project --project-root /absolute/path/to/project
api2mcp import /absolute/path/to/definition.json --name monitoring --scope global
```

Choose one command. Project storage creates the catalog at `<project>/.api2mcp/catalogs/monitoring.yaml`. Global storage creates it at `$XDG_CONFIG_HOME/api2mcp/catalogs/monitoring.yaml` when `XDG_CONFIG_HOME` is absolute, or `$HOME/.config/api2mcp/catalogs/monitoring.yaml` otherwise. Pass the catalog's absolute path to `list`, `configure`, `validate`, `update`, `serve`, or `agent install`. Existing catalogs, including those under `~/.api2mcp/catalogs/`, continue to work at their existing paths. For a custom location, use `--output PATH` instead of `--scope`. Omitting both retains the original behavior and creates `NAME.yaml` in the current directory.

The catalog refers to the source definition. You can point it at the original or import a reviewed copy under `definitions/NAME/` in the selected storage directory. Catalogs contain selection, profiles, confirmation rules, and connection settings. Keep credential values in environment variables or the macOS Keychain. Keep private definitions and catalogs out of Git in every project where you use project storage.

### REST destination and access profiles

This example uses the OpenAPI definition in `examples/pets.yaml`. The catalog connects to the REST API at `connection.url`. Configure the separate MCP endpoint in your client.

```yaml
name: pets
spec: examples/pets.yaml
connection:
  url: https://pets.internal.example.com
  oauth: false
  headers:
    Authorization: Bearer {env:USER_TOKEN}
tools:
  getPet:
    method: GET
    path: /pets/{id}
    enabled: true
    confirmation: required
profiles:
  reader: [getPet]
```

For `serve --config`, set the REST bearer credential with `connection.headers.Authorization` as shown above. Put the token in the server process environment as `USER_TOKEN`. The direct-definition `--token-env` flag does not apply to a catalog. Use `keychain` and `account` under `connection` for macOS Keychain. Authenticated catalogs require an explicit HTTPS URL. Validation resolves credentials locally without making an API request.

When profiles exist, pass `--profile reader` to both `validate` and `serve`. Each server instance exposes the intersection of enabled tools and its profile. Use separate instances and MCP tokens for distinct audiences. A client cannot switch profiles. Unknown profiles, empty selections and changes to a selected method or path block startup. Use update to review API changes. Catalogs with a single `connection` expose unprefixed tool names.

### Choose a REST environment in MCP

Add `environments` to a catalog to expose different operations for each destination through one MCP registration. This example assumes `pets-api.yaml` defines both `getPet` and `deletePet`.

```yaml
name: pets
spec: pets-api.yaml
environments:
  staging:
    url: https://pets-staging.example.com
    headers:
      Authorization: Bearer {env:PETS_STAGING_TOKEN}
    allow: [getPet, deletePet]
  production:
    url: https://pets.example.com
    confirmation: required
    headers:
      Authorization: Bearer {env:PETS_PRODUCTION_TOKEN}
    allow: [getPet]
tools:
  getPet:
    method: GET
    path: /pets/{id}
    enabled: true
  deletePet:
    method: DELETE
    path: /pets/{id}
    enabled: true
```

Ask the agent to “Get pet 42 from staging” to select `staging.getPet`, or “Get pet 42 from production” to select `production.getPet`. The destination is part of the tool name on each call. There is no session-wide switch. In the example only staging exposes `deletePet`.

Each environment needs an explicit base URL and its own `allow` list. A tool is exposed only when it is on that list, enabled in the catalog and included in the active profile when profiles are configured. Every client of the server can discover and invoke the tools exposed by that instance, subject to the configured confirmation rules. Configure environment credentials in the corresponding block. The legacy `connection` does not supply a default destination or credential for named environments. Run `validate` and restart the MCP server after editing the catalog.

Set `confirmation: required` on an environment to require a fresh confirmation for every call to that environment, including GET. The default, `auto`, prompts for mutating requests unless an approval for that tool already exists. Set `confirmation: once` on an environment or tool to prompt even for GET and offer **Confirm always**. **Confirm** permits only the current request. **Confirm always** saves approval for that tool in the current environment. If either the environment or tool uses `required`, every call needs a fresh confirmation. Prompts show the environment, HTTP method and destination before the REST request is sent. Cancel to stop the pending request.

To replace just the production allow list, pass `--env production`. Repeat `--allow` for every operation to keep in that environment, or use `--none` to clear it.

```sh
api2mcp configure --config pets.yaml --env production --allow getPet
api2mcp list --config pets.yaml --env production
```

The environment listing shows operations that are both allowed there and enabled globally. A profile selected at startup can restrict the tools further. Listing and configuring an environment work locally without contacting the API.

### Update a catalog

After changing the definition referenced by `spec`, preview the changes, apply them and check the effective selection.

```sh
catalog="$PWD/.api2mcp/catalogs/monitoring.yaml"
target/debug/api2mcp update --config "$catalog" --dry-run
target/debug/api2mcp update --config "$catalog"
target/debug/api2mcp validate --config "$catalog"
```

Update reads the local definition without resolving credentials or contacting the REST API. It keeps the catalog name, spec path and connection settings. Review the destination separately if a service moves. The comparison uses the operation ID, HTTP method and path. Parameter and body schemas are read from the definition at startup.

| Change | Selection and profiles | Confirmation |
| --- | --- | --- |
| Same ID, method and path | Preserved | Preserved |
| New ID | Disabled, outside all profiles | Auto |
| Same ID with a different method or path | Disabled, removed from profiles | Preserved |
| Removed ID | Deleted from the catalog and profiles | Deleted |

A rename counts as removal and addition. Update also removes deleted operations and operations with changed methods or paths from each environment’s `allow` list. Empty environment allow lists and empty profiles grant no access. Review new and changed tools with `list`, replace the selection with `configure`, then edit profile memberships as needed. Pass `--profile NAME` to validate each profile before restarting its server.

Preview and unchanged updates leave the file untouched. Applying changes atomically replaces the file and discards YAML comments. Invalid definitions, ambiguous IDs and definitions without supported operations abort the update. If an existing ID becomes unsupported, the update stops to preserve its rules. New unsupported operations are skipped.

## Run without a catalog

Build with stable Rust and Cargo. Start an API at the example address or override it with your own.

```sh
cargo build
target/debug/api2mcp examples/pets.yaml --allow getPet --base-url http://127.0.0.1:8080/v1
target/debug/api2mcp examples/collection.json --allow health
```

Each command starts a separate server and waits for newline-delimited JSON-RPC on stdin. For an MCP client, set the command to the absolute binary path and supply the remaining arguments individually, using an absolute definition path. Repeat `--allow` for each additional tool. Missing and ambiguous names stop startup. Use names of 1–128 ASCII letters, digits, dots, underscores or hyphens.

After initialization, call `getPet` with `{"id":"42","fields":"name age"}` to request `GET /v1/pets/42?fields=name+age`. Requests time out after 30 seconds. Redirects are disabled. Non-success responses produce a tool error. A `401` advises checking the REST credential. For an expired environment token, renew it in the client’s launch environment and restart the MCP server with that environment. For a Keychain token, update the configured entry and the next outbound request will read it. Responses must be UTF-8 and at most 1 MiB.

## Multiple APIs

Run `target/debug/api2mcp --config examples/apis.yaml` to expose `pets.getPet` and `monitoring.health`. The same configuration works with the remote transport flags below. Use YAML or JSON and resolve definition paths relative to the configuration file.

```yaml
apis:
  - name: pets
    file: pets.yaml
    allow: [getPet]
    base_url: https://pets.example.com/v1
    token_env: PETS_TOKEN
  - name: monitoring
    file: collection.json
    allow: [health]
```

Each entry needs a unique name (ASCII letters, digits, underscores or hyphens), a file and a nonempty allow list. Qualified tool names may contain up to 128 characters. Use `keychain` and `account` together for a macOS credential. The monitoring API above remains anonymous. Keep individual API flags separate from `--config`. A configuration error stops the entire server at startup.

## Tool results and confirmations

The text in `content` contains the original API body, including JSON formatting and whitespace, with credential redaction applied. JSON objects also appear directly as `structuredContent` using the API's field names. HTTP status and elapsed time appear in `_meta`. Non-success HTTP responses set `isError` and carry the API body.

```json
{"content":[{"type":"text","text":"{ \"id\": \"42\", \"name\": \"Milo\" }"}],"structuredContent":{"id":"42","name":"Milo"},"isError":false,"_meta":{"status":200,"elapsed_ms":42}}
```

Local failures set `isError` and include an `error` message in `structuredContent`. The status is null when no HTTP status is available. The `elapsed_ms` field reports whole milliseconds from the start of the REST attempt through response processing. Pending confirmations and failures before the HTTP attempt report null. Time spent waiting for confirmation is excluded.

```json
{"ok":false,"status":null,"elapsed_ms":null,"error":"Request not confirmed"}
```

With the default policy (`auto`), GET runs immediately. POST, PUT, PATCH and DELETE require confirmation unless an approval already exists. Set `confirmation: once` to ask even for GET, or `confirmation: required` to ask on every call.

When a call requires confirmation, the tool returns a pending `confirmation` object in `structuredContent`. Show the user its `message`. Offer **Confirm**, **Cancel** and, only when `allowAlways` is true, **Confirm always**. Call the tool named in `confirmation.tool` with its `token` and the explicit decision. Pass `{"confirm":true}` for one call, `{"confirm":false}` to cancel or `{"confirm":true,"always":true}` for permanent approval. A token expires after 60 seconds and can be used once in the same MCP session. The prompt omits headers, query values and request bodies. Only grant tool access to trusted clients, as the client supplies the decision.

### Saved approvals

**Confirm always** permits this call and future calls with **any arguments**, including different path parameter values, bodies and query parameters. The scope includes the canonical catalog or definition path, profile, stdio or HTTP listener address, tool name, method, effective REST base URL (including its path) and route template. Clients sharing that scope share approvals, including after a credential change. Use separate catalogs or profiles to isolate audiences. A saved approval never enables a disabled tool.

Approvals are stored separately from project files under `$XDG_CONFIG_HOME/api2mcp/approvals/grants.json` or `$HOME/.config/api2mcp/approvals/grants.json` if XDG_CONFIG_HOME is unset or relative. The file excludes credentials and request arguments. If a grant cannot be saved the call is blocked. Run these commands as the server user with the same configuration directory. Revocation applies to subsequent calls without a restart.

```sh
api2mcp approvals list
api2mcp approvals revoke APPROVAL_ID
```

## Remote MCP with OpenCode

Set USER_TOKEN to a strong shared secret in the client and server environments. Start the server on the proxy host.

```sh
target/debug/api2mcp examples/pets.yaml --allow getPet --listen 127.0.0.1:8787 --mcp-token-env USER_TOKEN
```

Expose /mcp through an HTTPS reverse proxy to http://127.0.0.1:8787/mcp. Forward Authorization and set the upstream Host to 127.0.0.1:8787. The listener only accepts loopback addresses and rejects requests carrying an Origin header. Use a native client. Preserve Mcp-Session-Id and MCP-Protocol-Version, allow GET and POST, and disable buffering for server-sent events. Keep requests for a session on the same server instance.

Add this to your OpenCode v2 configuration, replacing the example hostname with your proxy hostname.

```json
{
  "mcp": {
    "servers": {
      "api2mcp": {
        "type": "remote",
        "url": "https://mcp.example.com/mcp",
        "oauth": false,
        "headers": {
          "Authorization": "Bearer {env:USER_TOKEN}"
        }
      }
    }
  }
}
```

api2mcp always returns structured confirmations, including for OpenCode and its Code Mode bridge. Remove the obsolete `API2MCP_CONFIRMATION` setting from existing registrations. The client must show the pending confirmation and forward the user's decision as described above.

OpenCode expands the environment reference. All clients with this token can invoke every allowed tool. The server does not forward the incoming Authorization header to REST APIs. Configure a separate credential for outgoing requests if needed.

## Input subset

- GET, POST, PUT, PATCH and DELETE. Tools can change remote data. Only enable operations you intend the client to execute.
- OpenAPI 3.x JSON or YAML with explicit operationId. URL precedence is CLI override, then the first operation, path or document server. Use absolute HTTP(S) URLs without server variables. The override replaces the entire base including its path prefix.
- Use whole-segment path placeholders and query parameters. Both take strings. The reserved argument `body` accepts arbitrary JSON for application/json request bodies. Path Items, Parameters and Request Bodies support same-document JSON Pointer `$ref` values. External `$ref` values are rejected when resolving these objects. Operation parameters override path parameters with the same name and location. Schema validation, header/cookie parameters and complex serialization are outside this subset.
- When loading OpenAPI, api2mcp omits and warns about each numeric `minimum` or `maximum` outside the signed 64-bit range on an `integer` schema with `format: int64`. The omission is in memory and the source definition stays intact. Warnings include the YAML position when available. Write the exact endpoints as integer literals to avoid floating-point rounding. YAML numbers that cannot be represented outside these bounds still fail to load.
- Skipped OpenAPI operations are reported by HTTP method and one-based path number, with path keys ordered lexicographically.

### Postman Collection v2.1.0

Use the collection schema URL in [the example](examples/collection.json). Before importing, confirm which deployment and base URL you intend to use. The collection's `baseUrl` may refer to another environment. Import the local export with `api2mcp import collection.json --name information --base-url https://api.example.com`, replacing the example URL with the reviewed destination. Review the generated IDs with `api2mcp list --config information.yaml` before selecting tools.

| Feature | Behavior |
| --- | --- |
| URLs | Absolute string, `url.raw` or structured host, protocol, port and path. Collection variables such as `{{baseUrl}}` can supply the host. |
| Path variables | A segment such as `:id` becomes a required string argument. Supply it at call time. |
| Query | Simple string parameters. Repeated keys accept an array of strings and send one query pair per value. Enabled example values are exposed as schema defaults and sent when omitted. Callers can override them. Remove sensitive examples before import. |
| Headers | Literal `Accept`, `Accept-Language`, `Content-Type` and `X-ITX-User-Action` are forwarded. Other enabled headers cause the request to be skipped. Configure authentication separately. |
| Body | For raw JSON with `options.raw.language` set to `json`, provide the required `body` argument. Saved bodies are never replayed. |
| Names | New imports turn spaces into hyphens, trim trailing punctuation and limit generated IDs to 48 characters. Duplicate IDs use their folder path, such as `Admin.topics`. When an ID is shortened or normalizes to the same name as another tool, an identifying suffix keeps the names distinct. Existing catalog IDs are preserved during validation, serving and updates. |
| Scripts | Pre-request scripts and tests never run. Saved examples and inherited auth are ignored. |

When importing, `--allow topics` first matches the exact tool ID. If it is absent, it can select a unique GET path such as `/topics`. The catalog records the generated ID. Use that ID for subsequent configuration and MCP calls. For same-folder duplicates, the importer uses the folder, HTTP method and path to distinguish the requests.

For Postman, import reports the number of source requests separately from the operation summary. Exit code 0 indicates a complete import. Exit code 3 means the catalog was written with some requests skipped, even without `--allow`. A fatal error such as no supported operations or an unknown selection returns 1 and leaves the destination untouched.

For a private collection, follow the [testing runbook](TESTING_RUNBOOK.md) to choose `.api2mcp` storage and inspect the resulting catalog before sending HTTP requests.

## REST API bearer credentials

Pass `--token-env API_TOKEN` to read the token from the server environment, or `--keychain SERVICE --account ACCOUNT` to read a macOS generic password via /usr/bin/security. Keychain takes precedence when both are supplied. A Keychain lookup failure stops startup. Keychain credentials are read again for each outbound request, after any required confirmation. A failed lookup at that point returns a tool error before sending the request. Environment tokens are loaded when the server starts. Without either option requests are anonymous. Definition-level security schemes are ignored.

Each API has its own credential. All authenticated tools within that API must share one HTTPS origin. Use a reviewed base URL. Keep secrets out of definitions, URLs and command arguments. The server masks literal token matches in successful responses, but an API can still return sensitive or transformed data to the client.

Run `cargo test` for local stdio and loopback HTTP and HTTPS tests. The HTTPS test uses the `openssl` command to generate temporary test certificates and keys.

## Quality checks

The Verify workflow runs on pushes, pull requests and manual dispatches. It checks formatting, Clippy with warnings denied, locked dependencies and RustSec advisories. Cargo Deny rejects duplicate versions and unknown sources.

The test suite runs under LLVM coverage. The CRAP report combines coverage and cyclomatic complexity. A score above 8 counts as a warning. The initial budget is three warnings and cannot increase relative to the base revision. Missing scores and empty reports fail the check. Download the `crap-report` artifact to inspect individual functions.

For local verification with Cargo MCP, run `cargo_verify` with `locked`, `all_targets`, `deny_warnings` and `crap` set to true. Use `cargo_deny` with `bans` and `sources`, then `cargo_audit` for the security checks. See [.github/workflows/verify.yml](.github/workflows/verify.yml) for tool versions and the equivalent CLI commands.

## Plan

1. Define a normalized operation model and import a documented subset of OpenAPI 3.x JSON and YAML.
2. Expose explicitly selected operations over MCP stdio, with parameter and JSON body mapping, a base URL override, and HTTP error handling.
3. Add environment variable credentials and macOS Keychain support with explicit precedence and secret-safe diagnostics.
4. Import Postman Collection v2.1 using the same model. Document supported request features. Do not execute collection scripts or pre-request logic.
5. Expand compatibility, tests, security checks, documentation and distribution.

Interactive OAuth and complex Postman scripts are deferred.

