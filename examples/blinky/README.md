# blinky example

A 2-layer 60×40 mm board with an ATtiny85, AMS1117-3.3 LDO, decoupling capacitors, an LED and
a 2-pin power header, routed by sPCB-Routing (`seda route --optimize`).

Open or inspect it:

```bash
seda --project examples/blinky info
seda --project examples/blinky sch describe
seda --project examples/blinky erc
seda --project examples/blinky bom
seda --project examples/blinky board describe
seda --project examples/blinky board check
seda --project examples/blinky gerber
seda --project examples/blinky serve --port 8765
```

`seda save` regenerates the KiCad-compatible mirrors (`blinky.kicad_sch`, `blinky.kicad_pcb`,
`blinky.kicad_pro`) and derived reports under `out/` (git-ignored).
