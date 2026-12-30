# Baseline Profiler walkthrough

[Watch with captions](https://iamtatsuki05.github.io/baseline-profiler/#watch) · [Download MP4](https://iamtatsuki05.github.io/baseline-profiler/demo.mp4) · [Open the QA example](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=qa)

The video runs for 2 minutes 20 seconds. Choose English or Japanese captions in the player. The MP4 includes both subtitle tracks and 11 chapter markers. English narration uses the ElevenLabs Bella stock voice.

| Start | Follow along |
| --- | --- |
| 0:00 | Compare two recorded runs on the same two authored questions. |
| 0:37 | Restore the three windows of `synthetic-late` and inspect the winning answer. |
| 1:03 | Open the Python code that selects windows. |
| 1:17 | Replay the same decision with the CLI. |
| 1:28 | Check the [separate predictions on 10,570 SQuAD questions](../research/qa/RESULTS.md). |
| 1:46 | Trace a Python batch job and select the call to `compress`. |
| 1:56 | Compare [tracing costs on two GPUs](../research/scale/python.md#reusing-the-active-caller). |

The edit uses captured interface states, cursor movements and zooms. The terminal shows selected fields from the CLI response. The QA runner supplied the saved answers and processing stages. Replaying a candidate does not rerun the model. The GPU timings come from a separate GPT-2 workload.

## Repeat the two commands

Build the CLI with the [quick start](../docs/quickstart.md) and run from the repository root. Use a fresh filename for the batch job.

```sh
prof qa replay --input research/qa/demo.json \
  --run all_fixed --example synthetic-late --prefix 3 --json --text
prof --trace run --output batch.json -- python python/examples/report.py
prof view --input batch.json
```

The first command returns `Mira Chen` at `[3071, 3080)`. In the batch recording, open **Profile** and select `compress` in the timeline. The highlighted line calls `compress(data)`. Stop the viewer with Ctrl+C.

## Verify a narrated edit

Keep the MP4, both WebVTT files and `preview.png` together. Export captions from a new MP4 to unused paths. The check decodes the audio, checks the peak level of each chapter, and matches each web track to its embedded subtitles.

```sh
ffmpeg -i demo/baseline-profiler-demo.mp4 -map 0:s:m:language:eng -f webvtt demo/baseline-profiler-demo.vtt
ffmpeg -i demo/baseline-profiler-demo.mp4 -map 0:s:m:language:jpn -f webvtt demo/baseline-profiler-demo.ja.vtt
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
