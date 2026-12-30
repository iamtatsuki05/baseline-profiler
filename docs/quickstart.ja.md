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

## サンプリングで調べ、トレースで確認する

まずスタックをサンプリングして、観測頻度の高いフレームを探します。`app.py` を自分のスクリプトに置き換えてください。

```sh
prof python --output sample.json app.py
prof hotspots --input sample.json --json
prof --trace python --output trace.json app.py
prof view --input trace.json
```

**Profile** の **Hotspots** で関数を選ぶと、定義を確認できます。**Calls** を開いて関数名を検索し、個々の呼び出しを調べます。サンプルが表すのは観測回数で、呼び出し回数や実測時間ではありません。Python のインタープリタロックを長く保持するネイティブ処理は観測できないことがあります。[計測範囲の制約（英語）](capture.md)も確認してください。

## コマンドとワーカーを計測する

アプリの実行環境で、コマンドを `--` の後ろに指定します。次の例には Uvicorn と `app:app` のアプリが必要です。

```sh
prof --trace run --output api.json -- uvicorn app:app --workers 2
```

サーバーを通常の終了手順で停止し、`prof view --input api.json` で記録を開きます。**Profile** の **Run** でプロセスを選びます。記録ごとに独立した時計を使います。隔離モードのインタープリタや、切り離された子プロセス、強制終了したワーカーは計測できないことがあります。計測範囲とプロセス別の保存方法は[コマンドとワーカーの計測（英語）](capture.md#capture-a-python-command)を参照してください。

## オフラインでファイルを開く

[単体版ビューアー](https://iamtatsuki05.github.io/baseline-profiler/baseline-profiler.html)を HTML ファイルとして保存し、ブラウザで開きます。最初に質問応答の例が表示されます。**Import** から自分の記録をまとめて選ぶと、表示が切り替わります。ファイルはブラウザ内で読み込まれます。

## ローカルサーバーを起動する

ここからは複数の記録を比較する任意の手順です。

```sh
prof serve --data-dir .prof
```

サーバーを起動したまま [記録済みのデモ](http://127.0.0.1:8787/?demo)を開きます。デモに認証は不要です。`.prof` はデータと認証情報を含むため、バージョン管理から除外します。

## 記録済みの結果を読み込む

デモは `research/qa/demo.json` の4件を表示します。`all_fixed` と `first_fixed` を選んで **Compare selected** を押すと、処理した入力窓の数と指標を比較できます。

この質問応答の例では **QA** を開き、**Run** で `all_fixed`、**Question** で `synthetic-late` を選びます。**KEEP THE FIRST** の **3** を押すと、正解の注釈を含む窓が復元されます。保存済みのスコアから予測が「Mira Chen」に変わり、再推論は行いません。実行全体の指標は変わらず、未計測の窓数の処理時間は表示しません。[画面の操作（英語）](web.md#compare-recorded-answers)

## 自分の指標を読み込む

次の例を `my-run.json` として保存し、**Local files**、**Choose files** の順に選びます。すでに記録を開いている場合は **Import** を使います。数値は実測値に置き換えてください。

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
