---
name: seda-cli
description: Use when working with an sEDA project (schematic, BOM, PCB layout, DRC/ERC, routing, Gerber/manufacturing) from OpenCode. Drives sEDA only through the `seda` CLI so native project files stay valid and the open sEDA GUI updates live.
---

# sEDA CLI workflow

Use the `seda` executable from the project directory (or pass `--project <dir>`).
Never edit `.seda.json`, `.kicad_sch`, `.kicad_pcb`, or `out/` files by hand.
All project changes must go through sEDA commands so the native project, KiCad mirror,
history, and open GUI stay consistent.

## First checks

Run read-only checks before changing anything:

```sh
seda --project . info
seda --project . erc
seda --project . board check
seda --project . bom --format csv
```

`info` shows schematic/board counts, layers and outline. `board check` returns
native PCB DRC; `erc` returns schematic ERC. `board check` and `erc` include the
exact violation items needed for a fix.

## Editing safely

- Small direct edits: `seda board move ...`, `seda board add-track ...`,
  `seda board add-via ...`, `seda board remove-track ...`, `seda board add-zone ...`.
- Batch validated edits use JSON actions:

```sh
seda --project . apply-actions --file actions.json
```

Valid actions include `move_footprint`, `add_track`, `add_via`, `remove_via`,
`add_zone`, `set_netclass`, `update_rules`, and `add_waiver`.
After every edit re-run `seda --project . board check` and `seda --project . erc`.

## Routing

Use the sEDA-Routing engine through sEDA:

```sh
seda --project . route --optimize --grid 0.1 --passes 20 --attempts 1 --drc
seda --project . route --incremental --nets "NET1,NET2" --grid 0.08 --passes 20
```

Routing defaults and options are stored in the project (`routing`). Prefer
incremental routing for selected nets; always report unrouted nets, DRC errors,
via-in-pad risks, and track/via counts. Do not claim a route is complete when
`unrouted_count` is not zero.

## Validation and output

- DRC / ERC: `seda --project . board check`, `seda --project . erc`
- Manufacturing files: `seda --project . gerber --out out/gerbers`,
  `seda --project . bom --format jlc`, `seda --project . pos --format jlc`,
  `seda --project . package` (runs native DRC first and refuses to package a DRC-failing
  board unless `--allow-drc-errors` is explicitly requested)
- Render/inspect: `seda --project . board image --view 2d --out out/board.png`

Every mutating command auto-saves unless `--no-save` is passed. A running sEDA
GUI polls `/api/revision` and reloads external CLI saves automatically, so the
user can watch changes live.

## Version check / update

Do not upgrade sEDA unless the user asked. Read-only version check is safe:

```sh
seda update --check
seda update --list
```

Actual update: `seda update` (portable ZIP, SHA-256 verified, extracted under
`%USERPROFILE%\sEDA\updates`) or `seda update --installer --apply` (Windows installer).
The default release server is `http://192.168.0.25:9000/seda` (`--server` / `SEDA_UPDATE_URL`).

## Rules

1. Inspect before editing; state what changed and what was verified.
2. Do not run `seda serve` or `seda mcp` from the agent (long-lived servers).
3. Do not use destructive shell/file deletion; use sEDA commands or ask the user.
4. Report exact command results, remaining errors/warnings, and any unresolved
   limitations instead of guessing.
