# opencode-bridge

sEDA-only embedded subproject (version `0.1.102`) that exposes OpenCode as an
OpenAI-compatible local HTTP endpoint for the sEDA AI assistant.

```
sEDA AI panel / seda ai
        │ OpenAI /v1/chat/completions (streaming)
        ▼
opencode-bridge.exe  127.0.0.1:8790
        │ opencode run --format json --agent seda
        ▼
OpenCode (configured model + seda-cli skill)
```

## Build

```powershell
cargo build --release
# target\release\opencode-bridge.exe
```

The sEDA `scripts\make_dist.ps1` builds this subproject and bundles
`opencode-bridge.exe` next to `seda.exe` in the release folder, zip and installer.

## Run

```powershell
opencode-bridge.exe --project "C:\path\to\project" --init-project
opencode-bridge.exe --project "C:\path\to\project"
# optional: --port 8790 --agent seda --model local-rag/DeepSeek-V4.1-Flash-1214
#           --opencode "C:\path\to\opencode-cli.exe" --token local-secret
```

- `GET  /health`
- `GET  /v1/models`
- `POST /v1/chat/completions` (`stream` true/false)

`--agent` defaults to `seda`. `--opencode` can point to `opencode-cli.exe` or
`opencode.cmd`; otherwise `OPENCODE_BIN`, the desktop CLI path, `%APPDATA%\npm`
and `PATH` are checked. The process stays local (default `127.0.0.1:8790`).

## sEDA AI settings

In sEDA AI Settings (or `.seda/ai.json`):

- Base URL: `http://127.0.0.1:8790/v1`
- Model: `opencode/seda`
- Path: `/chat/completions`
- API key: optional, only when the bridge is started with `--token`

## OpenCode agent + skill

Install the bundled skill to the OpenCode skills registry (for example copy
`skills\seda-cli\` into a configured skills folder such as
`C:\MCP\skills\skills\seda-cli\` or `~/.config/opencode/skills/seda-cli/`).

Add a dedicated read-only-edit agent so the model drives sEDA through its CLI:

```jsonc
"agents": {
  "seda": {
    "description": "sEDA assistant - use the seda-cli skill and the seda CLI",
    "mode": "primary",
    "model": "local-rag/DeepSeek-V4.1-Flash-1214",
    "permissions": [
      { "action": "*", "resource": "*", "effect": "deny" },
      { "action": "read", "resource": "*", "effect": "allow" },
      { "action": "glob", "resource": "*", "effect": "allow" },
      { "action": "grep", "resource": "*", "effect": "allow" },
      { "action": "skill", "resource": "seda-cli", "effect": "allow" },
      { "action": "shell", "resource": "*", "effect": "allow" }
    ]
  }
}
```

The skill instructs the agent to use `seda --project . ...` for inspection,
edits, ERC/DRC, routing and manufacturing output. Because sEDA saves native
projects on CLI commands and the GUI polls `/api/revision`, edits made by the
agent appear in the open sEDA window automatically.
