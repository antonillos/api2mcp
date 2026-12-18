# api2mcp

Run selected REST operations as MCP tools over stdio or Streamable HTTP using the Rust MCP SDK (rmcp). Use trusted definitions and review the selected operations, destination and response data before connecting a client.

## Run

Build with stable Rust and Cargo. Start an API at the example address or override it with your own.

```sh
cargo build
target/debug/api2mcp examples/pets.yaml --allow getPet --base-url http://127.0.0.1:8080/v1
target/debug/api2mcp examples/collection.json --allow health
```

Each command starts a separate server and waits for newline-delimited JSON-RPC on stdin. For an MCP client, set the command to the absolute binary path and supply the remaining arguments individually, using an absolute definition path. Repeat `--allow` for each additional tool. Missing and ambiguous names stop startup. Use names of 1–128 ASCII letters, digits, dots, underscores or hyphens.

After initialization, call `getPet` with `{"id":"42","fields":"name age"}` to request `GET /v1/pets/42?fields=name+age`. Successful responses are returned as text. Requests time out after 30 seconds. Redirects are disabled. Non-success responses produce a generic tool error. Responses must be UTF-8 and at most 1 MiB.

## Remote MCP with OpenCode

Set USER_TOKEN to a strong shared secret in the client and server environments. Start the server on the proxy host.

```sh
target/debug/api2mcp examples/pets.yaml --allow getPet --listen 127.0.0.1:8787 --mcp-token-env USER_TOKEN
```

Expose /mcp through an HTTPS reverse proxy to http://127.0.0.1:8787/mcp. Forward Authorization and set the upstream Host to 127.0.0.1:8787. The listener only accepts loopback addresses and rejects requests carrying an Origin header. Use a native client. The transport is stateless.

Add this to opencode.json, replacing the example hostname with your proxy hostname.

```json
{
  "mcp": {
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
```

OpenCode expands the environment reference. All clients with this token can invoke every allowed tool. The server does not forward the incoming Authorization header to REST APIs. Configure a separate credential for outgoing requests if needed.

## Input subset

- GET, POST, PUT, PATCH and DELETE. Tools can change remote data. Only enable operations you intend the client to execute.
- OpenAPI 3.x JSON or YAML with explicit operationId. URL precedence is CLI override, then the first operation, path or document server. Use absolute HTTP(S) URLs without server variables. The override replaces the entire base including its path prefix.
- Use whole-segment path placeholders and inline query parameters. Both take strings. The reserved argument `body` accepts arbitrary JSON for application/json request bodies. Schema validation, references, parameter overrides, header/cookie parameters and complex serialization are outside this subset.
- Postman Collection v2.1.0 JSON with the canonical schema URL shown in examples/collection.json. Nested folders are supported. Select by exact request name. Use literal absolute URLs (string or url.raw) with simple unescaped paths, no query, headers or body. The override replaces the origin and prepends its path. Scripts, tests, inherited authentication, variables and saved examples are ignored. Scripts never run.

## REST API bearer credentials

Pass `--token-env API_TOKEN` to read the token from the server environment, or `--keychain SERVICE --account ACCOUNT` to read a macOS generic password via /usr/bin/security. Keychain takes precedence when both are supplied. Lookup failure stops startup. Without either option requests are anonymous. Definition-level security schemes are ignored.

A credential applies to every selected tool. Authenticated tools must share one HTTPS origin. Use a reviewed base URL. Keep secrets out of definitions, URLs and command arguments. The server masks literal token matches in successful responses, but an API can still return sensitive or transformed data to the client.

Run `cargo test` for local stdio and loopback HTTP tests.

## Plan

1. Define a normalized operation model and import a documented subset of OpenAPI 3.x JSON and YAML.
2. Expose explicitly selected operations over MCP stdio, with parameter and JSON body mapping, a base URL override, and HTTP error handling.
3. Add environment variable credentials and macOS Keychain support with explicit precedence and secret-safe diagnostics.
4. Import Postman Collection v2.1 using the same model. Document supported request features. Do not execute collection scripts or pre-request logic.
5. Expand compatibility, tests, security checks, documentation and distribution.

Interactive OAuth and complex Postman scripts are deferred.

