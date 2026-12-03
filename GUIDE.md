# arc-exporter

After saving a chart in Arcade-One, use this macOS CLI to export it as an MP4 or a single PNG frame. Full exports default to **120 fps** and use One's aspect ratio and note speed. If the preset's long edge is under 1920 pixels and its short edge is under 1080 pixels, the exporter renders at twice the preset width and height. The target bitrate scales with pixel count and frame rate. On the development machine, a full export uses **2248 × 1708, H.264, with a target of 80 Mbps**. Use `--max-mb 100` to have the exporter choose a video bitrate that fits the entire MP4 within 100 MB. Both modes support the opening, ending, original music and hit sounds.

## Usage

GitHub Releases provides native Apple Silicon and Intel builds. The installer verifies the archive checksum and uses Homebrew to install FFmpeg 8 if the shared libraries are missing. Set `ARC_EXPORTER_BIN_DIR` to choose the install directory. Local builds produce `dist/arc-exporter`. It requires the FFmpeg 8 dynamic libraries and uses the Metal and AVFoundation frameworks included with macOS. The installer runs `arc-exporter import` once from `/Applications/Arcade-One.app`. To choose another app during installation, set `ARC_EXPORTER_ONE_APP`. [Homebrew FFmpeg 8](https://formulae.brew.sh/formula/ffmpeg@8)

```sh
# From the source checkout
brew install ffmpeg@8
tools/package-macos.sh
dist/arc-exporter import --app "/Applications/Arcade-One.app"
dist/arc-exporter /path/to/song
```

The built-in Rust importer reads the local Unity bundle and sound banks offline and writes the asset pack to `~/Library/Application Support/arc-exporter/assets`. Exports then read those files locally. To use another location, set `ARC_EXPORTER_ASSETS` for both import and export. For example, run `export ARC_EXPORTER_ASSETS="$PWD/assets"` in the source checkout before importing. The repository ignores this directory. To refresh the pack after updating One, rerun the importer.

By default, each export gets the next available filename in the song directory, starting with `Rendering/arc-exp-v1.mp4`, then `arc-exp-v2.mp4`. The terminal shows the number of frames completed, the rendering speed and the estimated time remaining. When you specify an output with `-o`, add `--force` to replace an existing file once the new MP4 has finished muxing. A full export includes the opening animation. The music starts at 8 seconds, and the picture stays on screen for 4.2 seconds after the song ends.

```sh
arc-exporter . --hitsounds
arc-exporter . --max-mb 100
arc-exporter . --gameplay-only --hitsounds --max-mb 100
arc-exporter . --gameplay-only -o Rendering/gameplay.mp4
arc-exporter 2.aff --start 72.5 --duration 8 -o Rendering/check.mp4 --force
arc-exporter . --width 1920 --height 1080 --fps 60 --bitrate 12 -o Rendering/wide.mp4
```

To export a PNG, specify a time measured from the start of the music. The frame rate (`--fps`) determines which frame contains that instant. At 60 fps, for example, 47.043 seconds falls in frame 2822 (counting from zero), which starts at 47.033333 seconds. The exporter reads the frame directly from Metal. PNGs are saved as `Rendering/arc-exp-vN.png` and have their own numbering sequence.

```sh
arc-exporter . --frame 47.043
arc-exporter 2.aff --frame 1:12.500 -o frame.png
```

`--frame` also accepts whole milliseconds, for example `47043ms`.

In a full export, the default audio track plays the opening cue, followed by the original song at 8 seconds. Gameplay hit sounds are on the mixed track, where the last hit can ring out over the ending. With `--hitsounds`, the 48 kHz stereo AAC mix becomes the first audio track and plays by default. The separate music track uses 24-bit Apple Lossless (ALAC) and preserves the source sample rate and channel count. You can switch tracks in the player with either default. Use `--sfx-volume 0` to export the original music alone.

For clips, `--start` and `--duration` use the song timeline. Use `--gameplay-only` for a full export that matches the length of the song.

| Option | Effect |
| --- | --- |
| `--difficulty 2` | Select the difficulty when the input is a directory. The default is the last difficulty edited in One, falling back to 2. |
| `--speed 5.4` | Override One's note scroll speed. |
| `--hitsounds` | Make the mix of music and hit sounds the first and default audio track. |
| `--sfx-volume 0.65` | Set the gain for the opening cue and hit sounds. |
| `--width`, `--height` | Set output dimensions in pixels. If you supply one dimension, the other comes from One's original preset. |
| `--transfer bt709` | Convert the rendered sRGB image to the BT.709 transfer curve and tag the video accordingly. The default, `srgb`, matches One. |
| `--fps` | Set the number of frames rendered per second. Defaults to 120. |
| `--bitrate` | Set the target video bitrate in Mbps. |
| `--max-mb 100` | Limit the complete MP4 to 100,000,000 bytes. The exporter reserves space for the actual encoded audio and checks the final file size after muxing. Mutually exclusive with `--bitrate`. |
| `--encoder auto` | Full exports prefer libx264. Size-limited exports prefer SVT-AV1 on machines with hardware AV1 decoding, then try HEVC and H.264. You can also select `av1`, `hevc`, `x264` or `hardware` explicitly. |
| `--skin DIR` | Override imported textures with PNGs of the same name from this directory. |
| `--one-app PATH` | Use tap.wav and arc.wav from another Arcade-One.app bundle. |
| `RAYON_NUM_THREADS` | Set the number of Rayon worker threads. |

## Rendering and chart support

The HUD uses Exo Regular for the score, Exo SemiBold for the gauge value, GeosansLight Bold for the combo, and Kazesawa for the title, artist and difficulty. The imported Noto CJK font supplies missing glyphs. The pause button, score panel, gauge, jacket placeholder, opening shutters and hit-effect animation frames come from the local One installation. The HUD scales with the canvas. Notes and arcs use perspective projection in world space, with camera distance and field of view adjusted to the viewport aspect ratio. Long titles are compressed horizontally to fit One's panel width.

The default skin is based on the ARM64 binary, scenes and compiled Metal shaders from Arcade-One 4.0.0 (build 170). The addresses below are offsets within that build's GameAssembly image.

| Arcade-One implementation | Exporter behavior |
| --- | --- |
| `AdeSceneFeatures.DetermineHpBar` (`0x1124968`), `AdeHpBarOverflow.UpdateValue` (`0x11eb338`) | With the local preference `HpBarChange=1`, the gauge uses Overflow mode. It fills as notes are judged and switches textures at 70 and 100. UV clipping controls the fill, and the number has its own outline. |
| `ArcTimingManager.UpdateTrackSpeed` (`0x1230bd8`), `Track` material | The track is laid out in world space and sampled in perspective with mipmaps. Its texture phase follows the integral of the main timing group's BPM. It holds steady at zero BPM and reverses at negative BPM. |
| `ArcArcRenderer.BuildSegments` (`0x12db30c`) | One's `Legacy` and `ArcNum` settings determine segmentation, anchored at each arc's start. The judgment line and far clipping plane clip the existing segments, including their geometry, colors and UVs. |
| `ArcArcRenderer.BuildHead` (`0x12dc008`), `ArcArcSegmentComponent.BuildSegment` (`0x12dcc4c`) | Colored arcs and traces have a peaked cross-section with half-widths of 0.9 and 0.15 world units, respectively. Four vertices form two faces at the arc head, leaving the underside open. Connected sections share the arc body. Once judgment begins, the body is clipped along its mesh segments. |
| `ArcArcRenderer.UpdateHead` (`0x12dd2ac`), `UpdateHeightIndicator` (`0x12dfb28`), `UpdateArcCap` | The arc head, the height indicator extending to the ground and the diamond on the judgment plane are drawn separately. The indicator takes the arc's color. Position, opacity and visibility update as the arc approaches, is held and leaves. |
| `ArcTapNoteManager.RenderTapNotes` (`0x122cdb0`), `ArcHoldNoteManager.RenderHoldNotes` (`0x122208c`) | Floor note thickness scales with depth, scroll speed and BPM ratio. A hold shortens from the judgment line as it plays. Its far end is clipped using the original texture UVs. Floor notes use perspective texture sampling. |
| `ArcArcManager.RenderArcTaps` (`0x12d782c`), `ArcArcTap.set_LocalScale` (`0x12d8ba8`) | A standard sky note is 4.25 world units wide and 0.6 high. Its depth and the length of its ground shadow are calculated independently. Sky meshes from all timing groups are drawn in camera-depth order. |
| `ConnectionLine`, `SkyInput`, `CriticalLine` scene objects | Lines connecting simultaneous notes are 0.1 world units wide and use the color for the light or dark track. The Sky Input line and label sit on a vertical plane at heights of 5.5 and 5.6, respectively. They are projected and tilted with the chart camera. |
| `AdeCanvasScaler.HandleScaleWithScreenSize` (`0x10f4f88`) | The pause button, gauge and info panel use a 1920 × 1080 reference canvas. The combo uses 1280 × 720. Expand mode takes the smaller of the horizontal and vertical scale factors. |
| `ArcJudgeManager.PlayPureJudge` (`0x1223460`), `PureJudgeTap` and `PureJudge` | PURE particles span 8% of the viewport width. The chart camera projects them onto the screen, then they are offset to the effects layer at depth 12. Taps and sustained notes use separate rise and fade curves. |
| `ArcScoreManager.CalculateScore` (`0x1228e08`) | The combo and per-judgment bonus update immediately. The base score increases linearly over 500 milliseconds. |
| `TapNoteEffect`, `LongNoteJudge` particle prefabs | The square hit-effect texture spans 35% of the viewport width and plays 16 frames over 250 milliseconds. A hold emits one additive particle every 100 milliseconds, each with a lifetime of 490 milliseconds. The exporter interpolates between adjacent animation frames. |
| `ArcSceneControlManager.LateUpdate`, `ArcCameraManager.UpdateCameraPosition` | `enwidenlanes` independently controls the two outer lanes, their borders and the extended judgment line. `enwidencamera` moves the camera by up to 4.5 world units along each of the Y and Z axes while raising and widening Sky Input. Both transitions use milliseconds. |
| `ArcSceneControlManager.IsHideGroup`, `trackdisplay.DoTrack` / `DoBg`, `redline.OnAffCommand` | `hidegroup` controls visibility for its timing group. `trackhide`, `trackshow` and `trackdisplay` control the track and background overlay. Durations for `trackdisplay` and `redline` use seconds. Redline positions use a reproducible random seed. |

The visual comparison used the 2248 × 1652 gameplay area of One's window and three judgment times from the same archived AFF. At the equivalent 1124 × 826 viewport size, One's PURE texture was about 90 pixels wide. Particle seeds, blend brightness and some note positions still differ from frame to frame.

The exporter looks for OGG and JPG files with the same basename as the AFF, falling back to `base.ogg` and `base.jpg`. It reads the title, artist, difficulty and base BPM from `Arcade/Project.arcade`.

Supported chart features include taps and holds on lanes 0–5, three arc colors, traces, arctaps, arc smoothness, connection lines between simultaneous floor and sky notes, and independent scroll speeds for each timing group. The parser also supports `noinput`, `anglex` / `angley` approach angles for sky notes, `fadingholds`, AudioOffset and TimingPointDensityFactor. A custom hit sound named `foo_wav` uses `foo.wav` from the song directory. Camera events support translation, rotation, overlapping movements, `qi` / `qo` easing and `reset`. Other supported effects include `designant` decorative traces and sky notes, `tracecolRRGGBB`, variable-width sky notes and the built-in `arcahvdebris` and `arcahvdistort` background fades.

Events can span lines or share a line, and lines can end with comments. Reversed start and end times are corrected according to Arcade-plus rules. Invalid lane numbers and arctaps outside their parent arc are reported with line numbers and skipped. The parser preserves the time, position and direction of experimental `flick` events. These events produce no graphics or judgments during export. External script controllers are reported with line numbers. Rendering custom scene scripts requires their corresponding runtime.

An editor screenshot from One at 25.470 seconds and scroll speed 5.5 was used to check the arc head, cursor, height indicator and the Sky Input line crossing a floor note. Judgment particles appear in different states when the editor is paused and during autoplay. In revision 8 of the chart, the case where two holds obscured the blue and red arcs was reproduced at 160.183333 seconds, with a displayed score of 09870734 and a combo of 1024. Export frame 9611 with `--frame 160184ms --fps 60`. Song title rendering preserves subpixel sampling precision at the target dimensions. The score uses One's 83-point Exo glyphs and their actual advance widths. Outlines and drop shadows are baked into the glyph atlas.

## Implementation and build

Rust generates geometry for visible notes, and Metal submits one draw batch per frame. Four reusable frame slots let rendering and encoding overlap. For libx264, libx265 and SVT-AV1, Metal converts the image to video-range I420 planes using the BT.709 matrix. The VideoToolbox path shares frames through IOSurface. Audio and video work runs in parallel using Rayon. The exporter calls libavcodec, libavformat and libavfilter directly through ffmpeg-next and mixes audio in blocks. Software encoders send video packets through a bounded queue directly to the MP4 muxer, which reserves space for the index at the start of the file. VideoToolbox writes a temporary video before muxing in the audio tracks. Ctrl-C cancels the current export and cleans up its temporary files. When a file size limit is set, x264 uses up to 3 B-frames.

The public references for the camera and AFF interpolation come from Arcade-plus. [Camera](https://github.com/yojohanshinwataikei/Arcade-plus/blob/d157e35cbc3af869094775333a89cf0918aac166/Assets/Scripts/Gameplay/Managers/ArcCameraManager.cs) · [Arc coordinates](https://github.com/yojohanshinwataikei/Arcade-plus/blob/d157e35cbc3af869094775333a89cf0918aac166/Assets/Scripts/Gameplay/Utility/ArcAlgorithm.cs)

Building from source requires Rust, the Xcode Command Line Tools, pkg-config and the FFmpeg 8 development libraries. The packaging script builds a relocatable CLI for the current architecture, sets the FFmpeg dynamic library search paths and signs the executable locally.

```sh
export PKG_CONFIG_PATH="$(brew --prefix ffmpeg@8)/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
tools/package-macos.sh
cargo clippy --locked --all-targets -- -D warnings
```

On Windows, the renderer uses Direct3D 11 (`native/video_win.cpp` and `native/playfield.hlsl`) with the same 4-slot asynchronous readback pipeline, querying `ID3D11VideoDevice` for hardware AV1 decode support and probing `h264_nvenc`, `h264_amf`, `h264_qsv` and `h264_mf` for `--encoder hardware`. Building requires MSVC, LLVM (`LIBCLANG_PATH`) and an FFmpeg 8 shared development build (`FFMPEG_DIR`). Assets are imported from a local Windows Arcade-One folder into `%APPDATA%\arc-exporter\assets`.

```powershell
$env:FFMPEG_DIR = "C:\path\to\ffmpeg-8-shared"
$env:LIBCLANG_PATH = "C:\path\to\llvm\bin"
powershell -ExecutionPolicy Bypass -File tools/package-windows.ps1
.\dist\arc-exporter.exe import --app "C:\path\to\Arcade-One"
```

## Local benchmarks and validation

### Chart coverage

The parser processed all 1,955 AFF files in the local official song collection and 616 in the fan-made collection, including archived charts. Selected frames from Entity Zero, Designant, Deinosphainein and Testify were used to check camera movement, decorative traces, trace colors and six-lane sections.

On an M4 Pro, the default full export of Astral Quant Future produced a 167.23-second H.264 video at 78.93 Mbps. The file was 1.692 GB and took 53.82 seconds to export. The size-limited comparison used 2248 × 1708 at 120 fps, scroll speed 5.5, two audio tracks, gameplay only and `--max-mb 100`. For the same 18,604 frames, the original HEVC export was 98.68 MB and took 368.48 seconds. The SVT-AV1 export was 97.57 MB and took 68.57 seconds. Both files decoded in full, with consecutive video presentation timestamps exactly 1/120 second apart.

The size-limited H.264 export of Testify Beyond was 99.36 MB. Its 2,221 judgments span two six-lane sections, with lane widening starting at 87.303 and 157.078 seconds. In the symphony chart, the trace endpoint at combo 369 was checked frame by frame. The interpolated active endpoint stayed on the judgment plane.

Both libx264 and VideoToolbox tag the video with the sRGB transfer curve, BT.709 color primaries and the BT.709 Y′CbCr matrix. The test frame at 55.448 seconds was decoded with macOS AVFoundation and converted back to sRGB. The median midtone difference from the original Metal frame was 0 in 8-bit channel values.

On the local Apple M4 Pro, libx264 exported revision 9 of the symphony chart with `--gameplay-only --hitsounds` at 2248 × 1708, 60 fps and a target of 40 Mbps. The 9,827 frames took 27.54 seconds from setup through muxing. The entire file decoded successfully, with consecutive video presentation timestamps 1/60 second apart.

macOS AVFoundation selected the AAC track with hit sounds by default. At the first floor tap, 829 milliseconds into the chart, the isolated hit sound had a correlation of 0.9996 with the imported tap sample. All 7,222,830 samples per channel in the separate music track aligned with the source, with a maximum error of less than one 24-bit quantization step.

Using raw Metal frames rendered at the same scroll speed as the reference, the newer size-limited Astral Quant export improved track-region RGB PSNR at 7 of 8 sampled times. At the remaining time it was 0.49 dB lower. For each audio track, concatenating the packets produced identical SHA-256 hashes across the two exports.

A test skin with regularly spaced markers was used to measure track motion frame by frame at a base BPM of 120 and scroll speed 5.4. The texture advanced by 6.48 cycles per second at 120 BPM, 12.96 at 240 BPM and 0 during a stop.
