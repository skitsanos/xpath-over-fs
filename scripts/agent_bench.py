"""Print verified CSV samples for three equivalent agent workflows."""
import argparse
import csv
import json
import os
import platform
import subprocess
import sys
import tempfile
import time
import tracemalloc
from pathlib import Path

from agent_check import CLI, SERVER, fixtures

QUESTIONS = [
    ("collection", "pdf", "//directory[file[@extension='pdf']]", ["reports/2025", "reports/2026"]),
    ("data", "nearest", "//file[@extension='rs']/ancestor::directory[file[@name='Cargo.toml']][1]",
     [".", "vendor/dep"]),
    ("data", "missing", ("//directory[file[@name='Cargo.toml'] and directory[@name='src']"
     " and not(directory[@name='tests'])]"), []),
    ("data", "size", "sum(//file/@size)", 5),
    ("wide", "siblings", "count(//file/following-sibling::file)", 4095),
    ("deep", "sources", "count(//file[@extension='rs'])", 1024),
]


def encode(value):
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False).encode()


def build(base):
    fixtures(base)
    for name, levels in [("wide", 1), ("deep", 128)]:
        path = base / name
        for level in range(levels):
            path.mkdir()
            for i in range(4096 // levels):
                ext = "rs" if i % 4 == 0 else "txt"
                (path / f"f{i:04}.{ext}").write_bytes(b"x" if i % 8 == 0 else b"")
            path = path / "z"


def listing(root, question):
    # Simulate one list call per directory, plus a separate stat per requested size.
    todo = [(root, None)]
    paths = set()
    total = directories = stats = size = 0
    while todo:
        path, owner = todo.pop()
        with os.scandir(path) as entries:
            rows = sorted((e.name, "directory" if e.is_dir() else "file") for e in entries)
        size += len(encode(rows))
        directories += 1
        files = [n for n, kind in rows if kind == "file"]
        dirs = [n for n, kind in rows if kind == "directory"]
        if "Cargo.toml" in files:
            owner = path
        if question == "pdf" and any(n.endswith(".pdf") for n in files):
            paths.add(path)
        elif question == "nearest" and owner and any(n.endswith(".rs") for n in files):
            paths.add(owner)
        elif question == "missing" and "Cargo.toml" in files and "src" in dirs and "tests" not in dirs:
            paths.add(path)
        elif question == "size":
            for name in files:
                length = (path / name).stat().st_size
                size += len(encode({"size": length}))
                stats += 1
                total += length
        elif question == "siblings":
            total += max(0, len(files) - 1)
        elif question == "sources":
            total += sum(n.endswith(".rs") for n in files)
        todo.extend((path / n, owner) for n in dirs)
    if question in ("pdf", "nearest", "missing"):
        total = sorted(p.relative_to(root).as_posix() for p in paths)
    return total, size, directories, stats


def value(result):
    if result["type"] == "nodes":
        return [entry["path"] for entry in result["value"]]
    return result["value"]


def cli(root, xpath):
    with subprocess.Popen([CLI, "--json", "--strict", root, xpath], stdout=subprocess.PIPE) as proc:
        raw = proc.stdout.read()
        peak = ""
        if hasattr(os, "wait4"):
            _, status, usage = os.wait4(proc.pid, 0)
            proc.returncode = os.waitstatus_to_exitcode(status)
            peak = usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)
        assert proc.wait() == 0
    return value(json.loads(raw)["result"]), len(raw), peak


class Wire:
    """Measure exact stdio bytes independently of Python SDK model transformations."""
    def __init__(self, root):
        self.proc = subprocess.Popen([SERVER, "--workspace", "tree", root, "--metrics"],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.calls = self.size = 0

    def rpc(self, method, **params):
        self.calls += 1
        params["_meta"] = {"io.modelcontextprotocol/protocolVersion": "2026-07-28",
                           "io.modelcontextprotocol/clientInfo": {"name": "agent-bench", "version": "1"},
                           "io.modelcontextprotocol/clientCapabilities": {}}
        request = {"jsonrpc": "2.0", "method": method, "id": self.calls, "params": params}
        self.proc.stdin.write(encode(request) + b"\n")
        self.proc.stdin.flush()
        line = self.proc.stdout.readline()
        self.size += len(line)
        msg = json.loads(line)
        assert msg["id"] == self.calls
        return msg["result"]

    def setup(self, xpath):
        self.rpc("server/discover")
        self.rpc("tools/list")
        self.rpc("tools/call", name="fs_describe", arguments={})
        self.rpc("tools/call", name="fs_validate", arguments={"xpath": xpath})

    def query(self, xpath):
        args = {"workspace": "tree", "xpath": xpath, "page_size": 1}
        result = None
        pages = 0
        while True:
            reply = self.rpc("tools/call", name="fs_query", arguments=args)
            assert not reply["isError"], reply
            page = reply["structuredContent"]
            if result is None:
                result = page["result"]
            else:
                result["value"].extend(page["result"]["value"])
            if page["complete"]:
                break
            pages += 1
            args = {"cursor": page["cursor"]}
        return value(result), pages, json.loads(self.proc.stderr.readline())

    def close(self):
        self.proc.stdin.close()
        assert self.proc.wait(timeout=10) == 0


def measure(writer, root, question, xpath, expected, sample):
    tracemalloc.start()
    listing(root, question)
    _, peak = tracemalloc.get_traced_memory()
    tracemalloc.stop()
    for phase in ["cold", "warm"]:
        def record(method, start, calls, size, dirs, stats, memory, setup=0, failed=0, pages=0, phase=phase):
            elapsed = (time.perf_counter_ns() - start) // 1000
            writer.writerow([question, sample, phase, method, calls, setup, failed, pages, size,
                             elapsed, dirs, stats, memory])

        start = time.perf_counter_ns()
        answer, size, dirs, stats = listing(root, question)
        assert answer == expected
        record("listing", start, dirs + stats, size, dirs, stats, peak)
        start = time.perf_counter_ns()
        answer, size, rss = cli(root, xpath)
        assert answer == expected
        record("cli", start, 1, size, "", "", rss)
        start = time.perf_counter_ns()
        if phase == "cold":
            server = Wire(root)
            server.setup(xpath)
            setup = server.calls
        else:
            setup = 0
        answer, pages, metrics = server.query(xpath)
        assert answer == expected, (question, answer)
        record("mcp", start, server.calls, server.size, metrics["directory_reads"],
               metrics["metadata_reads"], metrics["worker_peak_heap"], setup, 0, pages)
        server.calls = server.size = 0

    start = time.perf_counter_ns()
    bad = server.rpc("tools/call", name="fs_query", arguments={"workspace": "unbound", "xpath": xpath})
    assert bad["isError"]
    answer, pages, metrics = server.query(xpath)
    assert answer == expected
    record("recovery", start, server.calls, server.size, metrics["directory_reads"],
           metrics["metadata_reads"], metrics["worker_peak_heap"], 0, 1, pages)
    server.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--samples", type=int, default=5)
    opts = parser.parse_args()
    print(platform.platform(), platform.python_version(), subprocess.check_output([CLI, "--version"]).decode().strip(),
          file=sys.stderr)
    output = csv.writer(sys.stdout, lineterminator="\n")
    output.writerow(["question", "sample", "phase", "method", "calls", "setup", "failed",
                     "continuations", "bytes", "us", "dir_reads", "metadata_reads", "peak_bytes"])
    with tempfile.TemporaryDirectory() as temp:
        base = Path(temp).resolve()
        build(base)
        for folder, *case in QUESTIONS:
            for index in range(opts.samples):
                measure(output, base / folder, *case, index + 1)
