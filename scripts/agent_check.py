"""Exercise installed xfsq and xfsq-mcp using the independent Python MCP SDK."""
import asyncio
import importlib.metadata
import json
import os
import re
import shlex
import shutil
import subprocess
import tempfile
from pathlib import Path

import mcp
from jsonschema import Draft202012Validator
from mcp.client.stdio import StdioServerParameters

REPO = Path(__file__).resolve().parents[1]
CLI = shutil.which("xfsq")
SERVER = shutil.which("xfsq-mcp")
assert CLI and SERVER, "Install both binaries and put them on PATH"


def fixtures(base):
    for name in ("data/src", "data/tests", "data/vendor/dep", "collection/archive/unfiled",
                 "collection/reports/2025", "collection/reports/2026", "collection/photos", "-inbox"):
        (base / name).mkdir(parents=True)
    for name in ("Cargo.toml", "README.md", "src/lib.rs", "tests/foo.rs",
                 "vendor/dep/Cargo.toml", "vendor/dep/example.rs"):
        (base / "data" / name).touch()
    (base / "data/src/main.rs").write_bytes(b"hello")
    for path, size in (("reports/2025/annual.pdf", 5), ("reports/2026/annual.pdf", 7),
                       ("photos/beach.JPG", 3), ("photos/lake.jpg", 0)):
        (base / "collection" / path).write_bytes(b"x" * size)
    for name in ("June notes.txt", ".keep"):
        (base / "-inbox" / name).touch()


def recipes(base):
    book = (REPO / "skills/xfsq/references/cookbook.md").read_text(encoding="utf-8")
    rows = []
    for section, cwd in zip(book.split("## Reference project"), [base, base / "data"], strict=True):
        for line in section.splitlines():
            if not line.startswith("| ") or "`xfsq " not in line:
                continue
            command, expected = line.split(" | ")[1:3]
            args = shlex.split(command.strip("`"))[1:]
            run = subprocess.run([CLI, *args], cwd=cwd, capture_output=True, timeout=15, check=False)
            status = 0 if expected.startswith("`") else int(expected)
            assert run.returncode == status and bool(run.stderr) == bool(status), command
            rows.append((cwd, args, status))
    assert len(rows) == 24
    return rows


def reference():
    doc = (REPO / "docs/reference-tree.md").read_text(encoding="utf-8")
    section = doc.split("## Expected results")[1].split("## Expected I/O")[0]
    cases = [expr.replace(r"\|", "|") for line in section.splitlines() if line.startswith("| `")
             for expr in re.findall(r"`([^`]+)`", line.split(" | ")[0])]
    assert len(cases) == 41
    return cases


async def call(client, name, args, *, error=False):
    reply = await client.call_tool(name, args)
    data = reply.structured_content
    assert reply.is_error == error and data == json.loads(reply.content[0].text), data
    if error:
        assert set(data) == {"version", "error"}
    return data


async def query(client, workspace, xpath):
    page = await call(client, "fs_query", {"workspace": workspace, "xpath": xpath, "page_size": 2})
    result = page["result"]
    while not page["complete"]:
        page = await call(client, "fs_query", {"cursor": page["cursor"]})
        result["value"].extend(page["result"]["value"])
    assert "cursor" not in page
    return result


async def cli_result(*args, cwd=None):
    raw = await asyncio.to_thread(
        subprocess.check_output, [CLI, "--json", *args], cwd=cwd, timeout=15
    )
    return json.loads(raw)["result"]


async def check_cookbook(client, rows):
    for cwd, args, status in rows:
        # Translate the documented recipes to workspace IDs. The two
        # CLI-only flags have no direct MCP counterpart.
        source = args[-1]
        root = args[-2] if len(args) > 1 else "."
        workspace = {"-inbox": "inbox", ".": "data"}.get(root, root)
        request = {"workspace": workspace, "xpath": source}
        for key in ["max-depth", "max-entries"]:
            if "--" + key in args:
                request[key.replace("-", "_")] = int(args[args.index("--" + key) + 1])
        if "--exclude" in args:
            # Compare the same count via the XPath filter, with its full traversal budget.
            request.update(xpath="count(//file[not(ancestor::directory[@name='vendor'])])", max_entries=12)
        if status in (1, 3):
            failure = await call(client, "fs_query", request, error=True)
            assert failure["error"]["code"] == {1: "workspace", 3: "entry_limit"}[status]
            continue
        reply = await call(client, "fs_query", request)
        json_args = [arg for arg in args if arg != "--null"]
        expected = await cli_result(*json_args, cwd=cwd)
        assert reply["complete"] and reply["result"] == expected, args


async def check_numbers(client, root):
    # Test the installed binaries. Dev dependencies can change Cargo feature selection.
    cases = {
        "1 div 11": 1 / 11, "1 div 53": 1 / 53, "-1 div 65": -1 / 65,
        "0.49999999999999994": 0.49999999999999994,
        "0.5000000000000001": 0.5000000000000001,
        "9007199254740991": 9007199254740991, "-0": "-0",
        "0 div 0": "NaN", "1 div 0": "Infinity", "-1 div 0": "-Infinity",
    }
    for expr, expected in cases.items():
        cli = await cli_result("--strict", "--", root, expr)
        server = await query(client, "data", expr)
        assert cli == server == {"type": "number", "value": expected}, (expr, cli, server)


async def check_paths(client, root):
    schema = json.loads((REPO / "docs/xfsq-v1.schema.json").read_text(encoding="utf-8"))
    paths = Draft202012Validator(schema["$defs"]["path"])
    names = ["..\n", "sub/..\n", "a\nb", "...", ".hidden"]
    for path in [".", *names]:
        paths.validate(path)
    for path in ["..", "../b", "a/..", "a/../b", "/a", "a//b", "a/", "a\0b"]:
        assert not paths.is_valid(path), path
    validator = Draft202012Validator(schema)
    validator.validate({"version": 1, "status": "error", "error": {
        "code": "depth_limit", "limit": 1, "message": "Depth exceeded", "path": "sub/..\n",
    }})
    if os.name == "nt":
        return
    (root / "sub").mkdir()
    for name in names:
        (root / name).touch()
    source = "//file | //file/@name"
    raw = await asyncio.to_thread(subprocess.check_output, [CLI, "--json", root, source], timeout=15)
    doc = json.loads(raw)
    validator.validate(doc)
    assert doc["result"] == await query(client, "inbox", source)
    nodes = doc["result"]["value"]
    for index in range(0, len(nodes), 2):
        entry, attribute = nodes[index:index + 2]
        assert attribute["owner"]["path"] == entry["path"]
        assert attribute["value"] == Path(entry["path"]).name
    assert {os.fsencode(n) for n in names} <= {os.fsencode(e["path"]) for e in nodes[::2]}


async def verify(base):
    server = StdioServerParameters(command=SERVER, args=[
        "--workspace", "data", str(base / "data"),
        "--workspace", "collection", str(base / "collection"),
        "--workspace", "inbox", str(base / "-inbox"),
        "--workspace", "src", str(base / "data/src"),
    ])
    cookbook = await asyncio.to_thread(recipes, base)
    async with mcp.Client(server, read_timeout_seconds=15) as client:
        assert str(client.protocol_version) == "2026-07-28"
        tools = await client.list_tools()
        assert [t.name for t in tools.tools] == ["fs_describe", "fs_validate", "fs_query"]
        profile = await call(client, "fs_describe", {})
        assert set(profile["workspaces"]) == {"data", "collection", "inbox", "src"}
        await call(client, "fs_validate", {"xpath": "//file["}, error=True)
        await call(client, "fs_query", {"workspace": "missing", "xpath": "/"}, error=True)
        await call(client, "fs_query", {"workspace": "data", "xpath": "x"*8193}, error=True)
        await call(client, "fs_query", {"workspace": "data", "xpath": "//file", "max_entries": 11}, error=True)
        await check_numbers(client, base / "data")
        for expr in reference() + ["/ | //file | //file/@size"]:
            expected = await cli_result("--strict", "--", base / "data", expr)
            assert await query(client, "data", expr) == expected, expr
        await check_cookbook(client, cookbook)
        # Agents often ask several questions at once. Each must get its own answer.
        together = [(ws, xpath) for ws in ("data", "collection") for xpath in ("count(//file)", "//file", "'x'")]
        answers = await asyncio.gather(*(query(client, *case) for case in together))
        for case, answer in zip(together, answers, strict=True):
            assert answer == await query(client, *case), case
        pdf = await query(client, "collection", cookbook[0][1][-1])
        assert [e["path"] for e in pdf["value"]] == ["reports/2025", "reports/2026"]
        assert (await query(client, "collection", cookbook[1][1][-1]))["value"] == 3
        assert (await query(client, "inbox", cookbook[6][1][-1]))["value"][0]["path"] == "June notes.txt"
        assert (await query(client, "src", cookbook[11][1][-1]))["value"] == []
        assert (await query(client, "data", "sum(//file/@size)"))["value"] == 5
        await check_paths(client, base / "-inbox")
        print("PASS", client.server_info, "protocol", client.protocol_version,
              "Python MCP", importlib.metadata.version("mcp"),
              "24 CLI recipes, 41 reference expressions, mixed nodes, exact numbers and error recovery")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp).resolve()
        fixtures(root)
        asyncio.run(verify(root))
