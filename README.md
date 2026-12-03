# Arc-exporter

YinMo19, Codex
---

> Disclaimer: This repository was developed by an AI AGENT.
>
> The README you are reading now was handwritten by me, but the rest is not. You can refer to the more detailed [AI-generated documentation](GUIDE.md) for development.

What it is
---

This is a Rust implementation of Arcaea's aff renderer that aims to achieve the best performance **on macOS**.

We use native Objective-C and Metal to render the texture and Rust's `rayon` crate to parallelise the work. On a MacBook with an M4 Pro chip, we have nearly 400 fps for rendering videos at a resolution of `2248 * 1708`.

Installation
---
```sh
# please add ~/.local/bin/ to your PATH.
curl -fsSL https://github.com/YinMo19/arc-exporter/releases/latest/download/install.sh | sh
```

The installer imports fonts, textures and sounds from `/Applications/Arcade-One.app`. If you keep [Arcade-One](https://a1.yyyr.org/) elsewhere, run `arc-exporter import --app "/path/to/Arcade-One.app"`. For a manual install, run `./arc-exporter import` from the extracted archive. The exporter then reads `~/Library/Application Support/arc-exporter/assets` on each run.

How to use
---
The help message is pretty self-explanatory and there is no need to introduce it anymore.

```sh
> arc-exporter -h
Render an Arcade-One chart as an MP4 video or a single PNG

Usage: arc-exporter [OPTIONS] [INPUT]
       arc-exporter <COMMAND>

Commands:
  import  Import graphics, fonts and sound effects from a local Arcade-One.app
  help    Print this message or the help of the given subcommand(s)

Arguments:
  [INPUT]  Song directory or a specific AFF [default: .]

Options:
  -o, --output <OUTPUT>          Output path (default: the next Rendering/arc-exp-vN.mp4 or .png)
  -d, --difficulty <DIFFICULTY>  Directory inputs use One's last working difficulty (or 2)
      --width <WIDTH>            Output width in pixels (small One presets render at 2× by default)
      --height <HEIGHT>          Output height in pixels
      --fps <FPS>                Frames per second for both full-quality and size-limited exports [default: 120]
      --encoder <ENCODER>        Video encoder (hevc uses FFmpeg's libx265) [default: auto] [possible values: auto, hardware, x264, hevc, av1]
      --transfer <TRANSFER>      Output transfer curve (sRGB matches One, BT.709 for video delivery) [default: srgb] [possible values: srgb, bt709]
      --bitrate <BITRATE>        Video target in Mbps (default scales One's rate with output pixels and fps)
      --max-mb <MAX_MB>          Maximum complete MP4 size in decimal MB, including all audio tracks
      --frame <TIME>             Save the frame at this song time, e.g. 47.5, 47500ms or 1:12.500
      --start <START>            Clip start on the song timeline, in seconds [default: 0]
      --duration <DURATION>      Length in seconds (default: through the end of the music)
      --gameplay-only            Export the song timeline without the opening and ending hold
      --speed <SPEED>            Note speed (defaults to the local One preference, otherwise 5.4)
      --hitsounds                Play the mix of music and hit sounds as the first/default audio track
      --sfx-volume <SFX_VOLUME>  Opening and hit-sound gain (0 exports music alone) [default: 0.65]
      --skin <SKIN>              Override the imported playfield textures with this skin directory
      --one-app <ONE_APP>        Override the imported hit sounds with WAVs from this Arcade-One.app
      --force                    Replace an existing output only after the new file is complete
  -h, --help                     Print help
  -V, --version                  Print version
```

License
---
[GPLv2 or later](license/GPL-2.0.txt).
