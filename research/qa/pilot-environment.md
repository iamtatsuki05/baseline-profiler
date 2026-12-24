# Recorded pilot environment

The original five-repeat study used CPython 3.12.12 on macOS arm64. The source snapshot in [demo.json](demo.json) under `profile.sources["research/qa/evaluate.py"]` matches the archived runner after the [one-string licensing correction](README.md#licensing-correction-and-source-provenance). The original evidence hashes are preserved. [results.json](results.json) records the model revision, dataset checksum and run settings.

The versions below document that historical environment. For new runs use the maintained [evaluation instructions](README.md).

```text
certifi==2026.11.20
charset-normalizer==3.5.3
filelock==4.7.0
fsspec==2026.9.0
hf-xet==1.8.2
huggingface-hub==0.36.2
idna==3.22
iniconfig==2.3.1
jinja2==3.1.6
markupsafe==3.0.4
mpmath==1.3.0
networkx==3.7
numpy==2.5.5
packaging==26.4
pluggy==1.7.0
pygments==2.21.1
pytest==9.0.2
pyyaml==6.0.5
regex==2026.12.23
requests==2.34.2
safetensors==0.8.0
setuptools==84.2.1
sympy==1.14.0
tokenizers==0.22.2
torch==2.10.0
tqdm==4.70.2
transformers==4.57.6
typing-extensions==4.16.0
urllib3==2.8.1
```
