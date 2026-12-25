# Baseline Profiler demo

[Watch the narrated walkthrough](https://iamtatsuki05.github.io/baseline-profiler/demo.mp4) · [Try the example](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=qa)

The public video runs for 1 minute 59 seconds. It uses the ElevenLabs Bella stock voice for English narration. The on-screen notes highlight key steps. The MP4 contains English subtitles and nine chapters. The project page also serves the subtitles as WebVTT for browsers that use a separate captions track.

The video follows the recorded `synthetic-late` example from a run comparison into the selected windows, model predictions and Python source. It uses captured UI states with edited cursor movements and zooms. The terminal sequence presents selected fields from the actual CLI output. Restoring a window ranks saved candidates without rerunning the model. The 24-question stress test is separate from the two-question example. See the [pilot results](../research/qa/RESULTS.md).

## Check a public cut

Keep `baseline-profiler-demo.mp4`, its matching `.vtt` and `preview.png` together. Extract the web captions from the final MP4 using FFmpeg, verify the streams and decode the recording. Run from the repository root.

```sh
ffmpeg -i demo/baseline-profiler-demo.mp4 -map 0:s:0 -f webvtt demo/baseline-profiler-demo.vtt
python3 demo/verify.py demo/baseline-profiler-demo.mp4
ffmpeg -v error -xerror -i demo/baseline-profiler-demo.mp4 -f null -
```

## Record a silent rehearsal

The screen capture scripts make a separate silent take for reviewing the UI. They do not generate the narrated edit. Use Bun 1.5.0, Chromium, Python and FFmpeg. Run `make build-web` at the repository root. In `web/`, run `bunx playwright install chromium` and then `bun run dev --port 4173`.

In another terminal at the repository root, run the following commands. Replace `RECORDED_FILE.webm` with the file printed by the recorder.

```sh
DEMO_URL='http://127.0.0.1:4173/?demo&run=1' bun demo/record.mjs
sh demo/encode.sh artifacts/raw/RECORDED_FILE.webm
python3 demo/captions.py
```

The silent MP4, captions and verification report stay under `artifacts/`. Use `REHEARSE=1` only for a short control-flow check. That capture is too short for the duration check.
