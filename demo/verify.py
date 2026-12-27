"""Check the narrated demo or a silent intermediate screen capture."""

import argparse
import json
import subprocess
from pathlib import Path


def verify(path, silent_take):
    meta = json.loads(
        subprocess.check_output(
            ["ffprobe", "-v", "error", "-show_streams", "-show_format", "-of", "json", path]
        )
    )
    videos = [s for s in meta["streams"] if s["codec_type"] == "video"]
    audio = [s for s in meta["streams"] if s["codec_type"] == "audio"]
    duration = float(meta["format"]["duration"])
    if len(videos) != 1 or not 60 <= duration <= 150:
        raise ValueError("Expected a single video between 60 and 150 seconds")
    video = videos[0]
    if (video["codec_name"], video["width"], video["height"]) != ("h264", 1920, 1080):
        raise ValueError("Expected 1920×1080 H.264 video")

    if silent_take:
        if audio:
            raise ValueError("Expected a silent rehearsal recording")
    else:
        if len(audio) != 1 or audio[0]["codec_name"] != "aac":
            raise ValueError("The public demo requires one AAC narration track")
        if abs(float(audio[0]["duration"]) - duration) > 0.5:
            raise ValueError("Narration must span the video")
        # A silent AAC track still passes a stream-count check.
        pcm = subprocess.check_output(
            [
                "ffmpeg",
                "-v",
                "error",
                "-xerror",
                "-i",
                path,
                "-map",
                "0:a:0",
                "-ac",
                "1",
                "-ar",
                "16000",
                "-f",
                "s16le",
                "-",
            ]
        )
        if not any(pcm):
            raise ValueError("The narration is silent")
        captions = subprocess.check_output(
            ["ffmpeg", "-v", "error", "-i", path, "-map", "0:s:0", "-f", "webvtt", "-"], text=True
        )
        if (
            "-->" not in captions
            or captions.strip() != path.with_suffix(".vtt").read_text().strip()
        ):
            raise ValueError("Web captions must match the embedded English subtitles")
    return {
        "file": path.name,
        "duration_seconds": duration,
        "width": video["width"],
        "height": video["height"],
        "codec": video["codec_name"],
        "audio_streams": len(audio),
        "bytes": path.stat().st_size,
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--silent-take", action="store_true")
    args = parser.parse_args()
    summary = json.dumps(verify(args.path, args.silent_take), indent=2)
    if args.silent_take:
        args.path.with_name("video-verification.json").write_text(summary + "\n")
    print(summary)
