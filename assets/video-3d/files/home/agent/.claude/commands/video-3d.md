Make a video of a 3D model: model it with forma, describe the shot (camera, moving parts, titles) in a JSON file, render it to MP4, WebM or GIF. Use when someone asks for a 3D animation, a turntable, a product or mechanism video, an exploded view, or "a video of this model".

Invocation: /video-3d $ARGUMENTS

Installed in this sandbox by sbxw's video-3d kit. Three steps, each with its
own tool, and nothing here needs Blender (it is not installed, and forma's
`.blend` export, which calls it, does not work here):

1. **Model** with `forma`: a script in, a `.glb` out.
2. **Describe the shot** in a JSON file: the reference is below.
3. **Render** with `video-3d`.

`video-3d doctor` says what is installed. If something is missing, the install
is still running or a host was refused: `bash ~/.local/bin/sbxw-install-video-3d`
runs it again and says which.

## 1. Model

Read `/home/agent/.sbxw/video-3d/forma/SKILL.md` for forma's language and
recipes (`forma spec` prints the short reference). What is specific here:

- Use the installed `forma` command, not `npx forma-3d`: it is the pinned
  version, and it works without the network. `forma-mcp` is on the PATH too,
  not registered as an MCP server.
- **One named part per thing that moves.** The shot file moves parts by the
  name they have in the script. Helpers start with `_` and are not exported.
- Export every part: `forma eval --strict --scene --out scene.glb --render check.png scene.forma`.
  Without `--scene` only the last part is exported. Look at `check.png`.
- Give parts a material (`mat(...)` with `metallic` and `roughness`): the
  render lights them as what they are.
- Note the numbers forma prints (`bbox`, `size`): pivots and moves are written
  in those coordinates.

## 2. The shot file

One JSON file describes one shot.

```json
{
  "model": "scene.glb",
  "unit": "mm",
  "duration": 6,
  "camera": { "keys": [
    { "t": 0, "azimuth": 20, "elevation": 25 },
    { "t": 6, "azimuth": 140, "elevation": 35, "distance": 0.9 } ] },
  "parts": {
    "wheel": { "pivot": [36, 0, 4], "keys": [
      { "t": 0, "rotate": [0, 0, 0] },
      { "t": 6, "rotate": [0, 0, -180], "ease": "linear" } ] } },
  "titles": [ { "text": "12 : 24 spur gears", "from": 0.5, "to": 5 } ]
}
```

Only `model` is required. A key that is not listed here is refused, with the
list of those that are.

### Frame of reference

Coordinates are the model's own, as forma writes them: **Z is up**, X to the
right and Y away from a camera at azimuth 0. Lengths (`move`, `pivot`,
`target`) are in `unit`. A `.glb` is always in metres: when the forma script
says `units("mm")`, say `"unit": "mm"` here and write the same numbers.

### Top level

| Key | Default | Meaning |
| --- | --- | --- |
| `model` | required | The `.glb`, relative to the shot file. |
| `out` | `<shot>.mp4` | `.mp4` (H.264), `.webm` (VP9) or `.gif`. `--out` wins. |
| `width`, `height` | 1280, 720 | Even whole numbers. 1080 and 1920 for a vertical video. |
| `fps` | 30 | Frames per second. |
| `duration` | 6 | Seconds. |
| `unit` | `"m"` | `m`, `cm`, `mm`, `um`, `in`, `ft`: the unit of every length in this file. |
| `background` | light grey gradient | `"#101418"`, or `["#top", "#bottom"]` for a gradient. |
| `light` | `"studio"` | `studio` (neutral, clear shadow), `soft` (even, faint shadow), `dramatic` (one strong light, dark surround: use with a dark background). |
| `exposure` | 1 | Brighter above 1, darker below. |
| `ground` | `true` | `true`: an invisible floor under the model that shows its shadow. `false`: none. `"#rrggbb"`: a floor of that colour. |
| `ease` | `"inOut"` | How a move goes from one key to the next, unless the key says otherwise: `inOut` (starts and ends gently), `linear` (constant speed), `in`, `out`. |
| `camera` | see below | |
| `parts` | none | What moves, by part name. |
| `titles` | none | Text over the picture. |
| `fade` | none | `{ "in": 0.5, "out": 0.5, "color": "#000000" }`: seconds of fade from and to the colour. |
| `audio` | none | A sound file, relative to the shot file. Cut at the video's end with a short fade, or padded with silence. Not for `.gif`. |
| `shadowReach` | 1.6 | How far around the model shadows are drawn, in model radii. Raise it when a part travels far and its shadow is cut. |

### Camera

The camera circles a point it looks at.

| Key | Default | Meaning |
| --- | --- | --- |
| `azimuth` | 30 | Degrees around the model. 0: in front (looking along +Y). 90: from the right (+X side). 180: from behind. Counts on past 360 for a full turn. |
| `elevation` | 20 | Degrees above the horizon, -89 to 89. |
| `distance` | 1.15 | 1: the whole model at rest just fits the frame. 0.5: twice as close. |
| `fov` | 35 | Vertical field of view, degrees. Lower is flatter, like a long lens. |
| `target` | the model's middle | `[x, y, z]`, or a part's name (its middle at rest). |

A camera that does not move: `"camera": { "azimuth": 40, "elevation": 30 }`.
A camera that moves: `"camera": { "keys": [ { "t": 0, ... }, { "t": 4, ... } ] }`.

### Keys

A key says what holds at time `t` (seconds). Keys are in time order. Between
two keys that give the same property, the value moves from one to the other;
before the first and after the last, it holds. A key gives only the properties
it changes. `"ease"` on a key shapes the move that arrives at it.

A turntable is one property over the whole shot, at constant speed:

```json
"camera": { "keys": [ { "t": 0, "azimuth": 0 }, { "t": 6, "azimuth": 360, "ease": "linear" } ] }
```

### Parts

`parts` maps a part's name to its motion. A part that is not named does not
move.

| Key | Meaning |
| --- | --- |
| `pivot` | The point the part turns and scales about: `[x, y, z]`, or a part's name. Default: the part's own middle. Give it for a wheel on an axle or a lid on a hinge. |
| `keys[].move` | `[x, y, z]`: how far from where it rests. |
| `keys[].rotate` | `[rx, ry, rz]` degrees about the model's X, Y and Z axes through the pivot. Counts on past 360. Turn about one axis at a time when you can. |
| `keys[].scale` | A number, or `[sx, sy, sz]`. 1 is the part's own size. |
| `keys[].opacity` | 0 (gone) to 1. |

Two gears that mesh turn in opposite directions, in the ratio of their teeth:
12 teeth turning 360 against 24 teeth turning -180. An exploded view is a
`move` per part, away from the middle, all on the same two times.

### Titles

| Key | Default | Meaning |
| --- | --- | --- |
| `text` | required | `\n` starts a new line. |
| `from`, `to` | the whole shot | Seconds. |
| `x`, `y` | 0.5, 0.88 | Where, as fractions of the frame: 0, 0 is the top left. |
| `size` | 0.06 | Letter height, as a fraction of the frame's height. |
| `align` | `"center"` | `left`, `center`, `right`: which end of the text sits at `x`. |
| `color` | dark on light, white on dark | `"#rrggbb"`. |
| `weight` | 600 | 300 to 800. |
| `font` | Liberation Sans | A font family installed in the sandbox. |
| `fade` | 0.4 | Seconds of fade in and out. |
| `shadow` | on a dark background | `true` or `false`. |

## 3. Render

```sh
video-3d sheet shot.json                 # frames from across the shot, in one picture, each stamped with its time
video-3d still shot.json --at 2.5        # that one frame, full size
video-3d render shot.json                # the video: <shot>.mp4, or --out file.mp4|.webm|.gif
```

- **Look before the long render.** Read the sheet (it is a PNG): is the model
  in frame the whole time, do the parts turn the right way about the right
  point, is the text readable. Fix the shot file and make the sheet again.
  A sheet takes seconds; a render takes about 0.1 to 0.3 s per frame at
  1280 x 720 (software rendering, no GPU).
- A wrong key, a part the model does not have, a time out of order: the
  command says which, before it renders anything.
- `--frames <dir>` also keeps every frame as a PNG.
- This sandbox has no display: give the person the path of the video, and show
  them the sheet or a still.
- Several shots make a film: render each, then join them with FFmpeg
  (`ffmpeg -f concat -safe 0 -i list.txt -c copy film.mp4`, same size and fps).
- The render starts a headless Chromium of its own, which only draws frames:
  it is not the browser the person watches, and it loads nothing from the
  network.
