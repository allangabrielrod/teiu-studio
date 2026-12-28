# Connecting an assistant to Teiú Studio

Tell the user these steps. **Never ask for the token in the conversation**, and do not read or
write the file that holds it: the user pastes it there themselves.

1. In Teiú Studio, open **AI access**, turn the server on and choose **Add assistant**.
2. **Copy config** gives the entry below. The token is shown only then.
3. Under the same screen, turn on the databases and tools this assistant may use. Everything is
   denied at first.
4. Paste the entry into the assistant's configuration and restart the assistant.

The copied entry:

```json
{ "mcpServers": { "teiu": { "command": "/path/to/teiu-studio", "args": ["mcp"], "env": { "TEIU_MCP_TOKEN": "…" } } } }
```

**Cursor:** paste it into `~/.cursor/mcp.json`.

**Claude Code:** pass what is inside `"teiu"` to the command:

```sh
claude mcp add-json --scope user teiu '{ "command": "…", "args": ["mcp"], "env": { "TEIU_MCP_TOKEN": "…" } }'
```

**Codex:** in `~/.codex/config.toml`. The longer tool timeout leaves room for the 60 seconds an
approval may take.

```toml
[mcp_servers.teiu]
command = "/path/to/teiu-studio"
args = ["mcp"]
tool_timeout_sec = 180

[mcp_servers.teiu.env]
TEIU_MCP_TOKEN = "…"
```

**OpenCode 2:** in `~/.config/opencode/opencode.json`:

```json
{
  "mcp": {
    "servers": {
      "teiu": {
        "type": "local",
        "command": ["/path/to/teiu-studio", "mcp"],
        "environment": { "TEIU_MCP_TOKEN": "…" }
      }
    }
  }
}
```
