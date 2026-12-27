"""Export source paragraph mapping without redistributing source passages."""

import json
from pathlib import Path

from evaluate import digest, squad

root = Path(__file__).resolve().parent
results = json.loads((root / "results.json").read_text())
a, b, data_hash = squad(root / ".cache/dev-v1.1.json", results["protocol"]["limit"])
manifest = {
    "data_sha256": data_hash,
    "sample_seed": 20261224,
    "examples": [
        {
            "id": x["id"],
            "original_context_sha256": digest(x["context"]),
            "reconstructed_context_sha256": digest(y["context"]),
            "source_paragraph": y["source_paragraph"],
            "block_start": y["block_start"],
            "original_gold": x["gold"],
            "reconstructed_gold": y["gold"],
        }
        for x, y in zip(a, b)
    ],
}
(root / "reconstruction-manifest.json").write_text(json.dumps(manifest, indent=2))
print(f"Validated {len(a)} reconstruction mappings")
