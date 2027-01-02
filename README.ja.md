<p align="center">
  <a href="https://iamtatsuki05.github.io/baseline-profiler/"><img src="web/project/public/preview.png" alt="Baseline Profiler — タイムラインで呼び出しを選ぶと、該当する Python のコードが開きます" width="100%"></a>
</p>

<h1 align="center">Baseline Profiler</h1>

<p align="center">
  <a href="https://iamtatsuki05.github.io/baseline-profiler/demo/"><strong>デモを試す</strong></a> ·
  <a href="https://iamtatsuki05.github.io/baseline-profiler/">プロジェクト</a> ·
  <a href="https://iamtatsuki05.github.io/baseline-profiler/docs/quickstart.ja.html">クイックスタート</a> ·
  <a href="https://iamtatsuki05.github.io/baseline-profiler/#watch">動画</a> ·
  <a href="docs/release-notes.md">リリースノート（英語）</a> ·
  <a href="README.md">English</a>
</p>
<p align="center">
  <a href="https://github.com/iamtatsuki05/baseline-profiler/actions/workflows/ci.yml"><img src="https://github.com/iamtatsuki05/baseline-profiler/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="pyproject.toml"><img src="https://img.shields.io/badge/Python-3.9%2B-246c54" alt="Python 3.9+"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-246c54" alt="MIT License"></a>
</p>

Python と Rust の呼び出しを記録し、時間のかかった処理とソースコードを調べます。ブラウザと `prof` コマンドは同じ JSON を読みます。

- 画面を試すには、[バッチ処理のデモ](https://iamtatsuki05.github.io/baseline-profiler/demo/)で `make_csv` を選びます。
- Python を計測するには、[手元で使う](#手元で使う)のコマンドを実行します。
- 分散実行では [torchrun のワーカーごとに記録](docs/capture.md#capture-torchrun-workers)できます。[Apple MPS と Cloud TPU の指標](docs/monitor.md#python-accelerator-metrics)も取得できます（リンク先は英語）。
- Rust を計測するには、CLI のビルド後に対象プロジェクトで `prof cargo run --release` を実行します。[Rust の手順（英語）](docs/rust.md)で必要なツールチェーンと SDK を確認してください。

## 実測データを開く

| 例 | 試せること |
| --- | --- |
| [バッチ処理](https://iamtatsuki05.github.io/baseline-profiler/demo/) | `make_csv` を選び、強調された呼び出し元から関数の定義へ移動します。 |
| [Web API](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=api) | **Scatter** で `args.compact` と `response_bytes` を選びます。返すデータの中身が同じでも、応答のサイズが変わることを確認できます。 |
| [質問応答](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=qa) | **Run** で `all_fixed`、**Question** で `synthetic-late` を選び、**KEEP THE FIRST** の **3** を押します。保存済みの予測が「Mira Chen」に変わります。再推論は行いません。 |
| [正誤の逆転](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=reversal) | **Replay** を押すと、入力窓が2つのときだけ正解します。年を取り違える例と、回答が長くなりすぎる例を切り替えられます。[データの出典](web/project/demo/squad/README.md) |
| [Rust の非同期タスク](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=rust) | タスクの親子関係と poll 内外の時間を確認し、記録されたコードへ移動します。 |

デモはブラウザだけで動きます。手元の記録をオフラインで見るには、[単体版ビューアー](https://iamtatsuki05.github.io/baseline-profiler/baseline-profiler.html)を HTML ファイルとして保存し、ブラウザで開きます。**Import** でサンプルを自分の記録に差し替えられます。

## 手元で使う

**0.1.0 はリリース準備中です。** PyPI と crates.io には未公開です。macOS または Linux に Make、Rust、Bun 1.5.0、Python 3.9 以上を用意して、閲覧画面を組み込んだ CLI をビルドします。

Windows では [PowerShell でのビルド手順（英語）](docs/windows.md)を参照してください。記録の閲覧にはブラウザだけで十分です。

```sh
git clone https://github.com/iamtatsuki05/baseline-profiler
cd baseline-profiler
make build
export PATH="$PWD/target/release:$PATH"

prof --trace python --output run.json python/examples/report.py
prof view --input run.json
```

`prof view` が表示する非公開 URL を開きます。**Profile** の **Calls** で `make_csv` を選び、記録されたソースコードを確認してください。確認が終わったら `Ctrl+C` で停止します。

`run.json` は上書きされません。再計測には別の出力ファイル名を使ってください。詳しい操作は[クイックスタート](docs/quickstart.ja.md)、CLI と Python SDK をまとめた wheel の作成は[配布手順（英語）](docs/releasing.md)を参照してください。

## Python製のコマンドを計測する

普段使っている環境で、コマンドと引数を `--` の後ろにそのまま指定します。

```sh
prof run --output tests.json -- pytest tests/
prof --trace run --output api.json -- uvicorn app:app --workers 2
prof run --output batch.json -- uv run batch.py
```

サーバーは通常の終了手順で停止し、ワーカーが記録を保存できるようにします。
`prof view --input api.json` で記録を開き、**Profile** の **Run** でプロセスを選びます。
記録ごとに独立した時計を使います。隔離モードのインタープリタや、切り離された子プロセス、強制終了したワーカーは計測できないことがあります。
子プロセスの計測範囲、ソースの扱い、保存形式は[コマンドとワーカーの計測（英語）](docs/capture.md#capture-a-python-command)を参照してください。
トレースの負荷や、複数ワーカー・複数GPUでの検証結果は[性能測定（英語）](docs/performance.md)にまとめています。

## 計測方法を選ぶ

```sh
prof python --no-source --output sample.json app.py
prof hotspots --input sample.json --json
prof --trace python --include-dependencies --output trace.json app.py
prof view --input trace.json
```

- **全体の傾向**を調べるにはサンプリングで観測頻度の高いフレームを探し、再実行時のトレースで呼び出し区間とソースを確認します。観測回数は呼び出し回数や関数の実測時間とは異なります。Python のインタープリタロックを長く保持するネイティブ処理は観測できないことがあります。
- **関数ごとの時間**を調べるには `--trace` を付けます。速度の比較は別途、計測を外して行います。
- **特定の処理**を測るには、次の例のように Python SDK を使います。`prof python` で起動するか、wheel を導入した環境で実行します。

ソースに機密情報がある場合は `--no-source` で記録から除外できます。[記録範囲（英語）](docs/capture.md)と[システム指標（英語）](docs/monitor.md)も参照してください。

```python
from baseline_profiler import argument, metric, profile


@profile
def summarize(rows):
    metric("items", len(rows))
    return sum(rows)


argument("batch_size", 32)
print(summarize(range(32)))
```

## エージェントと調べる

```sh
prof hotspots --input run.json --limit 5 --json
prof calls --input run.json --json
# prof calls で返されたイベント ID に 3 を置き換えます。
prof explain --input run.json --event 3 --json
```

[調査の手順（英語）](docs/inspect.md)に沿って、呼び出し元、インポート先の定義、システム指標を確認します。[実行の比較（英語）](docs/agent.md)では、調査の引き継ぎ、必要な実行回数の確認、変更前後の測定結果の検証を扱います。

`baseline_profiler.wandb.StepProfile` を使うと、各ステップで `run.log()` を 1 回呼ぶだけで、[学習損失と関数の実行時間を同じ W&B Run に記録できます（英語）](docs/integrations.md#profile-training-steps)。

[W&B への出力手順（英語）](docs/integrations.md#export-selected-metrics)では、`prof export wandb --dry-run` で指標と時系列を確認してから、オフラインの Run を作成できます。

## 非公開のワークスペースを使う

```sh
prof serve --data-dir .prof
```

[ローカルの画面](http://127.0.0.1:8787/)を開き、ワークスペースの管理キーで接続します。実行はプロジェクトやグループで整理できます。初期設定では手元の端末からのみ接続できます。外部から利用する場合は[サーバー設定（英語）](docs/cli-server.md)を確認してください。

期限付きリンクで共有するのは選んだ項目だけです。プロファイルやソースコードは含まれません。期限が切れるかリンクを無効にするまで、リンクを知っている人は誰でも閲覧できます。

[外部連携（英語）](docs/integrations.md) · [質問応答の実験結果（英語）](research/qa/RESULTS.md) · [設計（英語）](docs/architecture.md) · [開発手順（英語）](CONTRIBUTING.md) · [MIT](LICENSE)
