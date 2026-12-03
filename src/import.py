"""Import arc-exporter's graphics, fonts and audio from a local Arcade-One.app."""
import ctypes
import fcntl
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

TEXTURES = """
ArcBody ArcBodyHighlight ArcCap ArcTapShadow DiffBeyond DiffFuture DiffPast DiffPresent
HeightIndicator HoldNote HoldNoteDark HoldNoteDarkHighlight HoldNoteHighlight Info LaneHit
Pause ProgressGlow ShutterL ShutterR SkyInputLabel SkyInputLine SongJacketDark SongJacketLight
SongLoadShadow SongSelectRandom TapNote TapNoteDark arcahv-debris arcahv-srt auto base_conflict
base_light bg_darken dot_fr dot_pm hit_pure hp_bar hp_bar_clear hp_bar_hard hp_bar_overflow
hp_bar_overflow_clear hp_base hp_glow hp_grid hp_top hp_top_red note_conflict note_light
particle_arc redline tap_d tap_l title_back track track_critical_extra_dark track_critical_line
track_dark track_extralane_dark track_extralane_light track_lane_divider
""".split()

FONTS = {
    "Exo-Regular": "ttf",
    "Exo-SemiBold": "ttf",
    "GeosansLight-Bold": "ttf",
    "Kazesawa-Regular": "ttf",
    "Kazesawa-Semibold": "ttf",
    "NotoSansCJKsc-Regular": "otf",
}
CUES = {"song_confirm", "shutter_open"}
MARKER = ".arc-exporter-pack-v1"


def copy_scene_textures(streaming, dest):
    missing = set(TEXTURES)
    for name in TEXTURES:
        source = streaming / "Scenecontrol" / f"{name}.png"
        if source.is_file():
            shutil.copyfile(source, dest / source.name)
            missing.remove(name)
    return missing


def read_cue(clip, data):
    import fmod_toolkit

    resource = clip.m_Resource
    # The macOS player stores the FSB banks alongside the Unity bundle.
    bank = data / Path(resource.m_Source).name
    with bank.open("rb") as stream:
        stream.seek(resource.m_Offset)
        sound = stream.read(resource.m_Size)
    if len(sound) != resource.m_Size:
        raise ValueError(f"Incomplete audio bank {bank}")
    wav, = fmod_toolkit.raw_to_wav(sound, clip.m_Name, clip.m_Channels, clip.m_Frequency).values()
    return wav


def extract_bundle(data, pack, scratch):
    import UnityPy

    missing = copy_scene_textures(data / "StreamingAssets", pack / "skin")
    fonts = {}
    cues = set(CUES)
    for obj in UnityPy.load(str(data / "data.unity3d")).objects:
        if obj.type.name == "Texture2D":
            texture = obj.read()
            if texture.m_Name in missing:
                texture.image.save(pack / "skin" / f"{texture.m_Name}.png")
                missing.remove(texture.m_Name)
        elif obj.type.name == "Font":
            font = obj.read()
            name = font.m_Name
            if name in FONTS and font.m_FontData:
                raw = bytes(font.m_FontData)
                previous = fonts.get(name)
                # One also includes small UI font subsets. The score uses the
                # smaller of the two full Exo Regular faces in the playfield.
                prefer = min if name == "Exo-Regular" else max
                fonts[name] = raw if previous is None else prefer(previous, raw, key=len)
        elif obj.type.name == "AudioClip":
            clip = obj.read()
            if clip.m_Name in cues:
                (scratch / f"{clip.m_Name}.wav").write_bytes(read_cue(clip, data))
                cues.remove(clip.m_Name)

    missing |= FONTS.keys() - fonts.keys()
    missing |= cues
    if missing:
        raise ValueError(f"Missing in this Arcade-One build: {', '.join(sorted(missing))}")
    for name, raw in fonts.items():
        (pack / "fonts" / f"{name}.{FONTS[name]}").write_bytes(raw)


def prepare_audio(ffmpeg, streaming, scratch, dest):
    def convert(*args):
        subprocess.run([ffmpeg, "-nostdin", "-v", "error", *args], check=True)

    for name in ("tap", "arc"):
        convert("-i", streaming / f"{name}.wav", "-ac", "2", "-ar", "48000",
                "-f", "f32le", dest / f"{name}.f32le")

    # One plays the confirmation at 0 s and opens the shutter at 4 s.
    convert("-i", scratch / "song_confirm.wav", "-i", scratch / "shutter_open.wav",
            "-filter_complex", "[1:a]adelay=4000:all=1[open];[0:a][open]amix=normalize=0,apad",
            "-t", "5.8", "-ac", "2", "-ar", "48000", "-f", "s16le", dest / "opening.i16le")


def publish(pack, output):
    # Serialize publishers and swap complete directories atomically on macOS.
    fd = os.open(output.parent, os.O_RDONLY)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        if output.is_symlink():
            raise ValueError(f"Choose a directory instead of the symlink {output}")
        if output.exists() and any(output.iterdir()):
            if not (output / MARKER).is_file():
                raise ValueError(f"{output} already contains files. Choose an empty --output directory.")
            known = {path.relative_to(pack) for path in pack.rglob("*")}
            if any(path.relative_to(output) not in known for path in output.rglob("*")):
                raise ValueError(f"{output} contains extra files. Choose a different --output directory.")
            rename = ctypes.CDLL(None, use_errno=True).renamex_np
            if rename(os.fsencode(pack), os.fsencode(output), 2):  # RENAME_SWAP
                error = ctypes.get_errno()
                raise OSError(error, os.strerror(error), output)
        else:
            pack.replace(output)
    finally:
        os.close(fd)


def main(app, output):
    data = app / "Contents/Resources/Data"
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        ffmpeg = next((p for root in ("/opt/homebrew", "/usr/local")
                       if (p := Path(root) / "opt/ffmpeg@8/bin/ffmpeg").is_file()), None)
    if not ffmpeg:
        raise ValueError("The importer needs the ffmpeg command. Install it with brew install ffmpeg@8.")
    output = output.expanduser().absolute()
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".arc-import-", dir=output.parent) as tmp:
        scratch = Path(tmp)
        pack = scratch / "pack"
        for group in ("skin", "audio", "fonts"):
            (pack / group).mkdir(parents=True)
        extract_bundle(data, pack, scratch)
        prepare_audio(ffmpeg, data / "StreamingAssets", scratch, pack / "audio")
        (pack / MARKER).touch()
        publish(pack, output)
    print(f"Imported {len(TEXTURES)} textures, {len(FONTS)} fonts and 3 sounds to {output}")


if __name__ == "__main__":
    try:
        main(Path(sys.argv[1]), Path(sys.argv[2]))
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        sys.exit(f"Import failed: {error}")
