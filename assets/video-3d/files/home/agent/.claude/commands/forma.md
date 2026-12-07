Create, modify, inspect, render and export watertight 3D models with Forma, the headless modelling engine this sandbox has in place of Blender (/forma, wrong-nebula/forma). Use when a task involves 3D mesh or CAD generation: mechanical parts, gears, enclosures, brackets, threads, booleans, .glb / .step / .3mf / .stl / .obj export, preview renders or dimensioned blueprints.

Invocation: /forma $ARGUMENTS

Forma is installed in this sandbox by sbxw's video-3d kit, at
`/home/agent/.sbxw/video-3d/forma` (its npm version is in `.sbxw-rev` there).
**Read `/home/agent/.sbxw/video-3d/forma/SKILL.md` now and follow it**, passing
it the invocation above. What is specific to this sandbox:

- **Use the `forma` command.** Where SKILL.md writes `npx -y forma-3d ...`,
  run `forma ...`: it is the same WebAssembly build, pinned, already
  installed, and it needs no network. `forma-mcp` is on the PATH as well; it
  is not registered as an MCP server, so SKILL.md's "Option B, CLI" is the one
  that applies.
- **No Blender.** `.blend` export calls a local Blender, and there is none.
  Every other format works (`.glb`, `.step`, `.3mf`, `.stl`, `.obj`, `.png`,
  `.svg`).
- **More documentation**, offline: `AGENTS.md`, `llms.txt` and `docs/` in the
  same directory.
- **A video of the model** is the /video-3d command: export a `.glb` with
  `--scene`, then describe the shot.
- Forma is licensed GPL-3.0-or-later (`LICENSE` in the same directory). Say so
  to the person before copying Forma itself into something they distribute.
