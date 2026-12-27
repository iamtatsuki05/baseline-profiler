import json
import pathlib

root = pathlib.Path(__file__).resolve().parents[1] / "artifacts"
data = json.loads((root / "recording-scenes.json").read_text())


def stamp(t):
    ms = round(t * 1000)
    return f"{ms // 3600000:02}:{ms // 60000 % 60:02}:{ms // 1000 % 60:02}.{ms % 1000:03}"


lines = ["WEBVTT", ""]
for i, s in enumerate(data["scenes"]):
    end = (
        data["scenes"][i + 1]["seconds"]
        if i + 1 < len(data["scenes"])
        else data["duration_seconds"]
    )
    lines.extend([f"{stamp(s['seconds'])} --> {stamp(end)}", s["text"], ""])
(root / "silent-take.vtt").write_text("\n".join(lines))
