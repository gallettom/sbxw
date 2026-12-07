# video-3d kit

Videos of 3D models from inside a sandbox, without Blender. Opt-in:

```toml
kits = [..., "sbxw:video-3d"]
```

Three steps, each with its own tool:

1. **Model** with `forma` ([wrong-nebula/forma](https://github.com/wrong-nebula/forma)),
   a headless modelling engine made for agents: a short script in, a watertight
   `.glb` out (also `.step`, `.stl`, `.3mf`, `.obj`), with preview renders.
   It takes Blender's place for modelling.
2. **Describe the shot** in a JSON file: the camera's path, the parts that
   move (turn, slide, scale, fade), titles, a sound file.
3. **Render** with `video-3d`: `.mp4` (H.264), `.webm` (VP9) or `.gif`.

The agent gets two commands, `/forma` and `/video-3d`. The second holds the
whole method and the shot file's reference
(`files/home/agent/.claude/commands/video-3d.md`).

```sh
forma eval --strict --scene --out scene.glb scene.forma
video-3d sheet shot.json      # frames from across the shot, in one picture
video-3d render shot.json     # the video
video-3d doctor               # what is installed, and whether WebGL starts
```

## What it installs

At the sandbox's first start, by `files/home/agent/.local/bin/sbxw-install-video-3d`:

| What | From | Pinned by |
| --- | --- | --- |
| Forma 0.4.6 (`forma-3d`, the WebAssembly build; runs on the base kit's Node.js) | npm | version and sha512 of the tarball |
| three.js 0.187.0 (seven files of it: the module, the glTF loader, the studio light) | npm | version and sha512 of the tarball |
| `chromium-headless-shell`, `ffmpeg`, `fonts-liberation` | apt | not pinned: apt's version |

To update Forma or three.js, move the version and its sha512 together (the
registry's `dist.integrity`, in hex: `curl -s https://registry.npmjs.org/<name>/<version>`);
sandboxes pick it up at their next start. A tarball that does not match its
pin is not installed.

Not a caching kit: nothing is kept in `~/.sbxw/cache`. The npm downloads are
3 MB; Chromium is about 100 MB of packages per new sandbox. With
`template = "auto"` that is paid once per template.

## How a render works

`video-3d` (`files/home/agent/.sbxw/video-3d/render.mjs`, no dependencies)
checks the shot file whole before anything starts, serves a page and the model
on a loopback port, starts a headless Chromium on that page and feeds the
frames it posts back, in order, to FFmpeg. The page (`stage.js`) draws each
frame with three.js from the frame's time alone, so a render is repeatable and
a still is the video's own frame.

There is no GPU in a sandbox: WebGL is SwiftShader, Chromium's software
renderer. Count 0.1 to 0.3 s per frame at 1280 x 720.

That Chromium is a renderer, not a browser. It opens the one loopback page,
whose Content-Security-Policy allows nothing from anywhere else, and it is
killed when the last frame is in. It is not the browser the person watches in
sbxw's Browser panel (agent-skills' Chromium), and it does not replace it.

## The Vulkan loader

Chromium looks for the Vulkan loader SwiftShader needs (`libvulkan.so.1`) in
its own directory only. Debian's package ships one there. The Docker Hardened
Images build, which apt prefers when both repositories carry Chromium, does
not, and without it no page gets a WebGL context. The install script links the
system's loader into `/usr/lib/chromium` when the package has none, and
`video-3d doctor` asks a real page for a WebGL context instead of trusting a
version number.

## Network

The kit declares what it reaches (`deb.debian.org`, `security.debian.org`,
`dhi.io`, `registry.npmjs.org`): its `network-policy@1` allow rules join the
sandbox's policy when it is applied, so `sbxw.toml` needs no `network_allow`
entry for them. A render uses no network.

## Licences

Forma is GPL-3.0-or-later; three.js is MIT. Neither is copied into sbxw: each
is downloaded into the sandbox from npm, with its licence file. Check Forma's
licence before redistributing Forma itself.

## Verified, and not

Verified on arm64, in a sandbox: the install script, with the Docker Hardened
Images build of Chromium that apt picks there; a model made by forma; stills,
sheets, and renders to `.mp4`, `.webm` and `.gif`, with sound, on that build
and on Debian's (unpacked by hand). Not verified: amd64, the install script
on an image whose apt picks Debian's Chromium, and a create through sbx with
the kit applied.
