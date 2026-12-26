<p align="center">
  <a href="https://iamtatsuki05.github.io/baseline-profiler/"><img src="web/project/public/preview.png" alt="Baseline Profiler — タイムラインで呼び出しを選ぶと、該当する Python のコードが開きます" width="100%"></a>
</p>

<h1 align="center">Baseline Profiler</h1>

<p align="center">
  <a href="https://iamtatsuki05.github.io/baseline-profiler/demo/"><strong>デモを試す</strong></a> ·
  <a href="https://iamtatsuki05.github.io/baseline-profiler/">プロジェクト</a> ·
  <a href="https://iamtatsuki05.github.io/baseline-profiler/docs/">ドキュメント</a> ·
  <a href="https://iamtatsuki05.github.io/baseline-profiler/demo.mp4">動画</a> ·
  <a href="docs/release-notes.md">リリースノート</a> ·
  <a href="README.md">English</a>
</p>
<p align="center">
  <a href="https://github.com/iamtatsuki05/baseline-profiler/actions/workflows/ci.yml"><img src="https://github.com/iamtatsuki05/baseline-profiler/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="pyproject.toml"><img src="https://img.shields.io/badge/Python-3.9%2B-246c54" alt="Python 3.9+"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-246c54" alt="MIT License"></a>
</p>

**時間のかかった呼び出しを選び、Python のコードを開いて、実行ごとの処理の違いを調べられます。** ブラウザと Rust 製の `prof` コマンドは同じ JSON を読みます。エージェントにも、調べてほしい箇所をイベント ID で指定できます。

**Rust のプロジェクトでは、コードを変更せずに `prof cargo run --release` で計測できます。** [依存クレートを含む関数の呼び出し](docs/rust.md)を同じ画面で確認できます。長時間の実行でも、**Hotspots** には終了までに完了した呼び出しの集計が残ります。`--max-events` でタイムラインに残す件数を調整できます。非同期タスクの親子関係や独自の指標も記録する場合は、[Rust SDK](crates/baseline-profiler) をパス依存で追加してください。Python や Bun は不要です。crates.io ではまだ公開していません。

### 実測データを開く

| 例 | 試せること |
| --- | --- |
| [バッチ処理](https://iamtatsuki05.github.io/baseline-profiler/demo/) | `make_csv` を選び、強調された呼び出し元から関数の定義へ移動します。 |
| [Web API](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=api) | **Scatter** で `args.compact` と `response_bytes` を選びます。返すデータの中身が同じでも、応答のサイズが変わることを確認できます。 |
| [質問応答](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=qa) | 読み込む範囲を3区間に広げると、答えが「Mira Chen」に変わります。記録済みのスコアを使うので、再推論は不要です。 |
| [Rust の非同期タスク](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=rust) | タスクの親子関係と poll 内外の時間を確認し、記録されたコードへ移動します。 |

デモはブラウザだけで動きます。手元の記録をオフラインで見るには、[単体版ビューアー](https://iamtatsuki05.github.io/baseline-profiler/baseline-profiler.html)を HTML ファイルとして保存し、ブラウザで開いて **Import** を選んでください。

## 手元で使う

**0.1.0 はリリース準備中です。** PyPI には未公開です。macOS または Linux に Make、Rust、Bun 1.5.0、Python 3.9 以上を用意して、閲覧画面を組み込んだ CLI をビルドします。

Windows では [PowerShell から CLI をビルド](docs/windows.md)できます。記録の閲覧だけならブラウザで開けます。

```sh
git clone https://github.com/iamtatsuki05/baseline-profiler
cd baseline-profiler
make build
export PATH="$PWD/target/release:$PATH"

prof --trace python --output run.json python/examples/report.py
prof view --input run.json
```

`prof view` が表示する非公開 URL を開き、確認が終わったら Ctrl+C で停止します。CLI と Python SDK をまとめた wheel を作る方法は[配布手順](docs/releasing.md)にあります。

## 計測方法を選ぶ

```sh
prof python --no-source --output sample.json app.py
prof --trace python --include-dependencies --output trace.json app.py
```

通常のサンプリングは、観測できた時点のスタックを記録します。Python のインタープリタロックを長時間保持するネイティブ処理は、観測できないことがあります。詳細トレースでは Python の各呼び出しを記録する分だけ負荷がかかります。高速化の判定には別途、計測を外した実行を使ってください。ソースには機密情報が含まれることがあります。[記録範囲](docs/capture.md)と[システム指標](docs/monitor.md)も参照してください。

処理の一部だけを測る場合は、`prof python` で起動したスクリプトか、wheel を導入した環境から Python SDK を使います。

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
prof explain --input run.json --event 3 --json
```

イベント ID は実行ごとに異なります。調査中の記録から ID を選び、[呼び出し元・インポート先・システム指標](docs/inspect.md)を確認してください。[比較と検証の手順](docs/agent.md)では、調査の引き継ぎ、残りの計測予算の確認、変更前後を対にした実測結果の検証を扱います。

## 非公開のワークスペースを使う

```sh
prof serve --data-dir .prof
```

[ローカルの画面](http://127.0.0.1:8787/)を開き、ワークスペースに保存された管理キーで接続します。実行をプロジェクトやグループで整理でき、期限付きリンクでは選択した項目だけを共有できます。ソースやプロファイルは共有されません。初期設定では手元の端末からのみ接続できます。外部から利用する場合は[サーバー設定](docs/cli-server.md)を確認してください。

[外部連携](docs/integrations.md) · [質問応答の予備実験](research/qa/RESULTS.md) · [設計](docs/architecture.md) · [開発手順](CONTRIBUTING.md) · [MIT](LICENSE)
