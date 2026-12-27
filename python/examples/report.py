"""Build a compressed report from deterministic order data."""

import csv
import io
import json
import zlib

from baseline_profiler import argument, metric


def make_csv(count):
    rows = []
    for i in range(count):
        rows.append(f"{i % 32},{i % 197},{i % 89}\n")
    return "".join(rows)


def read_rows(data):
    return list(csv.reader(io.StringIO(data)))


def load_orders(count):
    data = make_csv(count)
    return read_rows(data)


def totals(rows):
    revenue = [0] * 32
    for shop, units, price in rows:
        revenue[int(shop)] += int(units) * int(price)
    return revenue


def rank_shops(revenue):
    return sorted(range(len(revenue)), key=revenue.__getitem__)


def summarize(rows):
    revenue = totals(rows)
    return rank_shops(revenue), revenue


def encode(rows, summary):
    return json.dumps([summary, rows]).encode()


def compress(data):
    return zlib.compress(data, level=3)


def export(rows, summary):
    data = encode(rows, summary)
    return compress(data)


def build_report(count):
    rows = load_orders(count)
    summary = summarize(rows)
    return export(rows, summary)


if __name__ == "__main__":
    argument("orders", 120000)
    report = build_report(120000)
    metric("report_bytes", len(report), unit="bytes")
    print(len(report))
