# 最初の実行記録を開く

付属の Python バッチ処理を計測し、`make_csv` の呼び出しから定義行に移動します。画面だけ試すなら[バッチ処理のデモ](https://iamtatsuki05.github.io/baseline-profiler/demo/)を開いてください。

[English](quickstart.md) · [Windows（英語）](windows.md) · [Rust（英語）](rust.md)

## アプリをビルドする

0.1.0 はリリース準備中です。macOS または Linux に Make、Rust と Cargo、Bun 1.5.0、Python 3.9 以上を用意します。

```sh
git clone https://github.com/iamtatsuki05/baseline-profiler
cd baseline-profiler
make build
export PATH="$PWD/target/release:$PATH"
```

`make build` はロックファイルに従って依存パッケージを取得し、閲覧画面を `target/release/prof` に組み込みます。画面のコードを変更したら再ビルドしてください。

## Python の実行を記録する

リポジトリのルートで実行します。自分のプログラムを調べるときは `python/examples/report.py` を差し替えます。

```sh
prof --trace python --output run.json python/examples/report.py
prof view --input run.json
```

1. `prof view` が表示した非公開 URL を開き、**Profile** に移動します。
2. **Calls** で `make_csv` を選びます。
3. **Definition** のファイル位置を押すと、定義行が強調されます。
4. ターミナルで `Ctrl+C` を押して閲覧を終了します。

`run.json` にはソースコードも入ります。共有前に内容を確認してください。再計測には別のファイル名を使います。

## ターミナルで確認する

```sh
prof hotspots --input run.json --limit 5 --json
prof calls --input run.json --json
```

`hotspots` は関数別の集計、`calls` は個々の呼び出しとイベント ID を返します。エージェントと同じ記録を調べるときは、この ID を指定できます。速度の比較には別途、計測を外した実行を使います。

[呼び出しの調査](inspect.md) · [エージェントでの比較](agent.md) · [Python の計測範囲](capture.md) · [外部連携](integrations.md)（各ガイドは英語）

## ローカルサーバーを起動する

ここからは複数の記録を比較する任意の手順です。

```sh
prof serve --data-dir .prof
```

サーバーを起動したまま [記録済みのデモ](http://127.0.0.1:8787/?demo)を開きます。デモに認証は不要です。`.prof` はデータと認証情報を含むため、バージョン管理から除外します。

## 記録済みの結果を読み込む

デモは `research/qa/demo.json` の4件を表示します。`all_fixed` と `first_fixed` を選んで **Compare selected** を押すと、処理した入力窓の数と指標を比較できます。

**QA** で `synthetic-late` を開くと、正解の注釈が先頭窓の外にあることが分かります。窓数を変えると、画面は保存済みのスコアから解答を選び直します。再推論は行わず、未計測の窓数の処理時間は表示しません。[画面の操作（英語）](web.md)

## 自分の指標を読み込む

次の例を `my-run.json` として保存し、**Import** から選択します。数値は実測値に置き換えてください。

```json
{
  "name": "batch-8",
  "args": {"batch_size": 8, "precision": "fp32"},
  "metrics": {"elapsed_s": 12.5, "items_per_s": 80},
  "status": "completed"
}
```

指標だけでも比較できます。ブラウザで読み込んだファイルはローカルに留まります。プロジェクトに保存するには[認証付きのインポート（英語）](cli-server.md#import)を使います。

## サーバーを停止する

`Ctrl+C` で停止します。`.prof` は次回の起動時にも使えます。ローカルで開いた JSON は元のファイルを保管してください。
