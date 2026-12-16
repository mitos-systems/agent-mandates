"""Check the bounded TLA+ models and export one replay per labelled edge."""
import argparse
from collections import deque
import json
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]


def value(s):
    if s.startswith("{"):
        return sorted(json.loads("[" + s[1:-1] + "]"))
    return json.loads({"TRUE": "true", "FALSE": "false"}.get(s, s))


def traces(dot):
    states, edges, initial = {}, [], None
    for line in dot.splitlines():
        if not re.match(r"^-?\d", line):
            continue
        if " -> " in line:
            src, dst, event = re.match(r'(-?\d+) -> (-?\d+) \[label="(\w+)"', line).groups()
            if event != "Next":
                edges.append((src, dst, event))
            continue
        node, label = re.match(r'(-?\d+) \[label="(.*)"', line).groups()
        if "style = filled" in line:
            initial = node
        data = {}
        for term in label.replace(r'\"', '"').split(r"\n"):
            name, raw = term.removeprefix("/\\\\ ").split(" = ")
            data[name] = value(raw)
        states[node] = data
    if not initial or not edges:
        raise ValueError("TLC did not produce a labelled state graph")
    paths = {initial: []}
    queue = deque([initial])
    cases = []
    while queue:
        start = queue.popleft()
        for src, dst, event in sorted(edges, key=lambda e: e[2]):
            if src != start:
                continue
            path = paths[src] + [event]
            cases.append({"events": path, "expected": states[dst]})
            if dst not in paths:
                paths[dst] = path
                queue.append(dst)
    if len(paths) != len(states) or len(cases) != len(edges):
        raise ValueError("incomplete graph traversal")
    return cases


parser = argparse.ArgumentParser()
parser.add_argument("--check", action="store_true")
args = parser.parse_args()
with TemporaryDirectory() as temp:
    for model in ("Delegation", "Agreement", "Dispatch"):
        graph = Path(temp) / (model + ".dot")
        subprocess.run(["tlc", "-workers", "1", "-metadir", str(Path(temp) / model),
                        "-dump", "dot,actionlabels", str(graph), model],
                       cwd=ROOT / "spec/formal", check=True)
        results = traces(graph.read_text())
        content = "".join(json.dumps(case, sort_keys=True) + "\n" for case in results)
        output = ROOT / "crates/agent-mandates/tests/fixtures" / (model + ".jsonl")
        if not args.check:
            output.write_text(content)
        elif output.read_text() != content:
            raise ValueError(f"stale traces for {model}")
        print(f"{model} has {len(results)} replays")
