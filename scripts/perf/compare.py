#!/usr/bin/env python3
"""여러 커밋의 빌드를 같은 기계에서 번갈아 실행해 중앙값을 비교한다.

  python3 scripts/perf/compare.py --fixtures <폴더> --rounds 7 \\
      --core <이름>=<perf 실행 파일> ... --ui <이름>=<dist 폴더> ... --markdown 결과.md --json 결과.json

첫 이름이 기준이다. 공용 러너는 값이 흔들리므로, 중앙값이 10% 넘게 다르고
회차별로 짝지은 비율도 5번 중 4번 이상 같은 쪽일 때만 표시한다.
"""
import argparse
import json
import os
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

failures = []
SCENARIOS = ["start", "values", "styles", "cf", "data"]


def measure(command, results, label, round_no):
    done = subprocess.run(command, capture_output=True, text=True, timeout=900)
    if done.returncode:
        # 나머지 측정은 살린다. 끝에서 실패로 끝난다.
        failures.append(f"{label}: {' '.join(map(str, command[1:]))}: {done.stderr.strip()[-1000:]}")
        print(failures[-1], flush=True)
    if done.stderr.strip():
        print(f"{label}: {done.stderr.strip()[:500]}", flush=True)
    for line in done.stdout.splitlines():
        name, _, value = line.rpartition("\t")
        if name:
            results.setdefault(name, {}).setdefault(label, []).append(float(value))


def verdict(base, new, threshold=0.10):
    """(중앙값 비율, 표시)"""
    b, n = statistics.median(base), statistics.median(new)
    if b == 0:
        return 1.0, ""
    ratio = n / b
    pairs = [y / x for x, y in zip(base, new) if x]
    slower = sum(p > 1 + threshold / 2 for p in pairs)
    faster = sum(p < 1 - threshold / 2 for p in pairs)
    if ratio > 1 + threshold and slower >= 0.8 * len(pairs):
        return ratio, "**느려짐**" if n - b >= 0.05 else ""
    if ratio < 1 - threshold and faster >= 0.8 * len(pairs):
        return ratio, "빨라짐" if b - n >= 0.05 else ""
    return ratio, ""


def spread(values):
    """회차 사이의 흔들림: 사분위 범위의 절반 / 중앙값"""
    if len(values) < 4 or not statistics.median(values):
        return 0.0
    q = statistics.quantiles(values, n=4)
    return (q[2] - q[0]) / 2 / statistics.median(values)


def number(v):
    return f"{v:,.0f}" if v >= 100 else f"{v:.1f}" if v >= 10 else f"{v:.2f}"


def table(results, labels):
    out = ["| 항목 | " + " | ".join(labels) + " | " + " | ".join(f"{l} 비율" for l in labels[1:]) + " | 흔들림 | |", "| --- |" + " ---: |" * (2 * len(labels)) + " --- |"]
    for name, by in results.items():
        if labels[0] not in by:
            continue
        cells = [number(statistics.median(by[l])) if l in by else "" for l in labels]
        verdicts = [verdict(by[labels[0]], by[l]) if l in by else (1.0, "") for l in labels[1:]]
        noise = max(spread(v) for v in by.values())
        out.append(f"| {name} | " + " | ".join(cells) + " | " + " | ".join(f"{r:.2f}" for r, _ in verdicts) + f" | ±{noise * 100:.0f}% | {verdicts[-1][1] if verdicts else ''} |")
    return "\n".join(out) + "\n"


def pair(text):
    label, _, path = text.partition("=")
    return label, Path(path).resolve()


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--core", action="append", default=[], type=pair)
    p.add_argument("--ui", action="append", default=[], type=pair)
    p.add_argument("--fixtures", type=Path)
    p.add_argument("--rounds", type=int, default=7)
    p.add_argument("--scenarios", default=",".join(SCENARIOS))
    p.add_argument("--markdown", type=Path)
    p.add_argument("--json", type=Path)
    a = p.parse_args()
    results = {}
    here = Path(__file__).resolve().parent
    for i in range(a.rounds):
        order = (lambda v: v[::-1]) if i % 2 else (lambda v: v)
        for scenario in a.scenarios.split(","):
            for label, binary in order(a.core):
                with tempfile.TemporaryDirectory(prefix="cellx-perf-") as work:
                    measure([binary, scenario, a.fixtures, work], results, label, i)
        for label, dist in order(a.ui):
            measure(["node", here / "ui.mjs", dist], results, label, i)
        print(f"{i + 1}/{a.rounds}회", flush=True)
    labels = list(dict.fromkeys(l for l, _ in a.core + a.ui))
    text = table(results, labels)
    print(text)
    if a.markdown:
        a.markdown.write_text(f"{a.rounds}회 번갈아 실행한 중앙값 (ms, 크기·메모리는 이름의 단위 또는 MB), CPU {os.cpu_count()}개\n\n{text}")
    if a.json:
        a.json.write_text(json.dumps(results, ensure_ascii=False, indent=1))
    if failures:
        sys.exit("\n".join(dict.fromkeys(failures)))


if __name__ == "__main__":
    main()
