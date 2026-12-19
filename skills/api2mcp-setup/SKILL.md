---
name: api2mcp-setup
description: Guide a user through importing an API definition into project or global api2mcp storage and preparing its MCP registration.
---

# Set up api2mcp

1. Confirm the trusted OpenAPI document or Postman Collection v2.1, catalog name, intended REST environment, and operations to expose. Request missing values without asking for credential values.
2. Before writing any files, use the agent's available user dialogue to offer **Project**, **Global**, and **Cancel**. Show the absolute storage directory and resulting `catalogs/NAME.yaml` path for each available scope. Project uses `.api2mcp` under the user-confirmed absolute project root. Global uses `$XDG_CONFIG_HOME/api2mcp` when `XDG_CONFIG_HOME` is absolute, or `$HOME/.config/api2mcp` otherwise. If no dialogue tool is available, ask in chat and wait. Cancellation ends setup without writing.
3. Before writing inside a Git repository, verify that Git excludes the destination and that it is untracked. If the check fails, ask the user to arrange the exclusion or explicitly choose a path outside the repository. Leave the repository's ignore rules untouched. Ask separately for approval to stage a reviewed definition under `definitions/NAME/` in the selected storage directory, or use the existing trusted definition. Preserve relative references, leave the original in place, and avoid overwriting existing files or writing through symbolic links. Skip copying files that contain secrets. Keep credentials in environment variables or the macOS Keychain.
4. Run exactly one matching import command, with placeholders replaced by the agreed values. Add `--base-url` only when overriding the REST destination. Add `--allow ID` only for operations the user approved.

   ```sh
   api2mcp import SOURCE --name NAME --scope project --project-root ABSOLUTE_ROOT
   api2mcp import SOURCE --name NAME --scope global
   ```

5. Use the absolute catalog path from the import result for `list` and `validate` and review any skipped operations. If a valid catalog requires registration, ask which client to register with and use `api2mcp agent install CLIENT --config ABSOLUTE_CATALOG_PATH` with that approval. Use `--print` to prepare a merge into existing client configuration. Ask the user to start a new client session after registration.
6. Only exercise a tool against the approved REST environment with the user's authorization. The storage choice takes place during setup, before serving. MCP confirmation governs individual API calls.
