# Local demo recording

The recording uses the running application and imported measured runs. It does not fabricate results or generate audio. Caption overlays are presentation-only and do not alter app data.

Prerequisites: Bun 1.5.0, Playwright with Chromium, and FFmpeg. Run `bun install --frozen-lockfile` in `web`, then `bunx playwright install chromium`. Start the app on port 4173 with `bun run dev -- --port 4173` in `web`. In another terminal at the repository root, run the following commands.

```sh
DEMO_URL='http://127.0.0.1:4173/?demo&run=1' bun demo/record.mjs
# Use the raw .webm path printed by the recorder:
sh demo/encode.sh artifacts/raw/RECORDED_FILE.webm
python3 demo/captions.py
```

Optional `PLAYWRIGHT_MODULE` supplies an existing Playwright module path; optional `CHROMIUM_PATH` selects an installed Chromium executable. No browser account or credentials are used.

This independent exploratory CPU pilot is not confirmation pair 1. The demo uses the redistributable synthetic example `synthetic-late`, whose late annotated span is absent from the first window. The candidate scores come from actual model inference. Prefix replay selects among frozen candidates; it neither reruns the model nor estimates latency for intermediate prefixes. Measured full-run metrics cover both bundled questions; they are not per-question latency or a confirmed speedup result.

The deliverable is a silent H.264 MP4 with English captions, under 150 seconds. The raw recording, scene screenshots, contact sheet, frame probes, and JSON verification are private artifacts next to this script.

Verification uses FFprobe for duration, dimensions, codec, and audio-stream absence, then fully decodes the MP4. The 10-second contact sheet is accompanied by one screenshot per scene. `REHEARSE=1` shortens caption holds for a control-flow rehearsal; rehearsal output is not the deliverable.
