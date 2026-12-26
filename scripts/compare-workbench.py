"""Local matched-pair benchmark: previous and candidate binaries on one fixture.

python3 scripts/compare-workbench.py PREVIOUS CANDIDATE OUTPUT --rounds 4
All commands use an ASCII terminal, disposable files, no OS cache flush,
no clipboard, no update checks and no network. Copies stay inside the
disposable fixture, and conflicts are always cancelled.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import tempfile
import time

bench = runpy.run_path(str(Path(__file__).with_name("verify-workbench-latency.py")))
Runner, Session = bench["Runner"], bench["Session"]
step, summarize, sample = bench["step"], bench["summarize"], bench["sample"]
idle, delta = bench["idle"], bench["counter_delta"]
ESC = b"\x07"


def key(s, keys, token, *, absent=None):
    def ready(text):
        return token in text and (not absent or absent not in text)
    if ready(s.screen.text):
        raise AssertionError(f"Ambiguous initial screen for {keys!r}: {token}")
    return step(s, keys, ready)


def timer(s, action, settle=.05):
    # Sample at task boundaries only. The script's own CPU is excluded.
    s.read(.08)
    a = sample(s.process.pid)
    result = action()
    s.read(settle)
    b = sample(s.process.pid)
    return {"latency": result, **delta(a, b),
            **{k: b[k] for k in b if k.endswith("_bytes")}}


def files(runner, folder, count, runs):
    start = time.perf_counter()
    with Session(runner, folder, width=100, height=30) as s:
        step(s, None, lambda t: "a000000.txt" in t and "Loading directory" not in t and "q quit" in t)
        result = {"first_list_ms": (time.perf_counter()-start)*1000,
                  "first_list_counters": sample(s.process.pid)}

        s.read(.4)  # Include the initial history flush before isolating the next task.

        def filtering():
            key(s, "/", "Filter  ")
            enter, back = [], []
            for _ in range(runs):
                enter.append(key(s, "a", "Filter  a"))
                back.append(key(s, b"\x7f", "Filter  ", absent="Filter  a"))
            key(s, ESC, "q quit", absent="Filter  ")
            return {"first_letter_ms": enter[0][0], "common_letter": summarize(enter),
                    "erase": summarize(back)}

        result["filter"] = timer(s, filtering)

        def prefix_edits():
            # Keep a common prefix, try different next digits and backspace.
            # The first query and the broader results are measured separately
            # to distinguish cold scans from reusing recently filtered rows.
            prefix = os.path.commonprefix(("a000000", f"a{count-1:06}"))
            key(s, "/", "Filter  ")
            key(s, prefix, "Filter  " + prefix)
            narrow, widen = [], []
            for i in range(runs):
                digit = str(i % 10)
                full = "Filter  " + prefix + digit
                narrow.append(key(s, digit, full))
                widen.append(key(s, b"\x7f", "Filter  " + prefix, absent=full))
            key(s, ESC, "q quit", absent="Filter  ")
            return {"narrow": summarize(narrow), "backspace": summarize(widen)}

        result["edit_prefix"] = timer(s, prefix_edits)

        def navigation():
            key(s, " ", "sel 1")
            moves = []
            for _ in range(runs):
                moves.append(key(s, "j", ">   a000001.txt"))
                moves.append(key(s, "k", ">*  a000000.txt"))
            return summarize(moves)

        result["navigation"] = timer(s, navigation)
        s.read(.25)

        def burst():
            ms, size = key(s, "j"*81, ">   a000081.txt")
            size += len(s.read(.25))
            return {"ms": ms, "bytes": size}

        result["burst"] = timer(s, burst)
        result["mark_all"] = timer(s, lambda: key(s, "a", f"sel {count} ")[0])
        result["copy_buffer"] = timer(s, lambda: key(s, "yy", f"buf COPY {count}")[0])
        # Same directory guarantees a conflict for every file. Only cancel.
        def conflict():
            completed = f"conflicts: {count}"
            start = time.perf_counter()
            feedback, _ = step(s, "p", lambda t: "Checking destination" in t or completed in t)
            if completed not in s.screen.text:
                key(s, None, completed)
            return {"first_feedback_ms": feedback,
                    "all_checked_ms": (time.perf_counter()-start)*1000}
        result["conflicts"] = timer(s, conflict)
        key(s, ESC, "q quit", absent="CONFLICT")
        s.quit()
    return result


def reading(runner, root, runs, seconds):
    path = root / "stream.log"
    path.write_text("".join(f"event-{n:04} stable line\n" for n in range(2000)))
    result = {}
    with Session(runner, path, width=100, height=30) as s:
        step(s, None, lambda t: "event-0000" in t)
        result["preview"] = idle(s, seconds)
        result["open_log_ms"] = key(s, "L", "event-1999")[0]
        result["following"] = idle(s, seconds)
        key(s, " ", "Log | paused")
        result["paused"] = idle(s, seconds)
        # A paused read must not emit newly appended rows until resumed.
        with path.open("a") as out:
            out.write("catch-up sentinel\n")
        s.read(.35)
        assert "catch-up sentinel" not in s.screen.text
        result["resume_ms"] = key(s, " ", "catch-up sentinel")[0]

        def append():
            latencies, total_bytes = [], 0
            with path.open("a") as out:
                for n in range(runs):
                    token = f"append-{n:05}"
                    started = time.perf_counter()
                    out.write(token + "\n")
                    out.flush()
                    _, size = key(s, None, token)
                    total_bytes += size
                    latencies.append(((time.perf_counter()-started)*1000, size))
            return {**summarize(latencies), "bytes_until_match": total_bytes}

        result["append"] = timer(s, append)
        separate = []
        with path.open("a") as out:
            for i, delay in enumerate([.61, .79, .67, .82, .58, .93]):
                s.read(delay)
                token = f"isolated-{i}"
                start = time.perf_counter()
                out.write(token + "\n")
                out.flush()
                _, size = key(s, None, token)
                separate.append(((time.perf_counter() - start) * 1000, size))
        result["isolated_appends"] = summarize(separate)
        key(s, "q", "Preview | raw", absent="Log |")
    return result


def small(runner, root, runs, places=True):
    """Time keyboard -> usable rows for a cached-on-disk small directory."""
    project = root / "small"
    child = project / "nested"
    child.mkdir(parents=True, exist_ok=True)
    (child / "inside.txt").write_text("read me")
    (project / "outside.txt").write_text("read me")
    with Session(runner, project, width=40, height=12, places=places) as s:
        step(s, None, lambda t: "outside.txt" in t)
        def visit():
            into, back, opened = [], [], []
            for _ in range(runs):
                into.append(key(s, b"\r", ">   inside.txt"))
                opened.append(key(s, b"\r", "read me"))
                key(s, "q", ">   inside.txt")
                back.append(key(s, "h", ">   nested/"))
            return {"enter": summarize(into), "return": summarize(back), "open": summarize(opened)}
        s.read(.4)
        # The measured CPU/energy interval includes the deferred visit save.
        result = timer(s, visit, settle=.5)
        if places:
            assert {item["path"] for item in runner.state()} >= {str(project), str(child)}
        s.quit()
    return result


def typing(runner, root):
    directory = root / "keyboard"
    directory.mkdir(exist_ok=True)
    for i in range(180):
        (directory / f"entry-{i:03}.txt").write_text(f"row {i}\n")
    with Session(runner, directory, width=136, height=36, places=False) as s:
        s.expect("list", ">   entry-000.txt", "row 0")
        output = {}
        def action(name, command, expected):
            s.read(.15)
            start = sample(s.process.pid)
            ms, count = key(s, command, expected)
            count += len(s.read(.15))
            output[name] = {"ms": ms, "bytes": count, **delta(start, sample(s.process.pid))}

        for n in (31, 32, 33, 65, 129):
            action(f"move_{n}", "j" * n, f">   entry-{n:03}.txt")
            key(s, "gg", ">   entry-000.txt")
        action("edge", "k"*128 + "j", ">   entry-001.txt")
        action("ignored", "~"*128 + "j", ">   entry-002.txt")
        for name, command in [("path", ":"+"z"*240), ("filter", "/"+"z"*128),
                              ("actions", "o"+"z"*55)]:
            action(name, command+"END", "zzzEND")
            key(s, ESC, "q quit", absent="zzzEND")
        s.quit()
        return output


def copy_batches(runner, root):
    """Time real, no-overwrite transfers between disposable directories."""
    result = {}
    for scenario, count, size in (("small", 512, 256), ("large", 1, 64 * 1024 * 1024)):
        source = root / ("source-" + scenario)
        source.mkdir(exist_ok=True)
        destination = runner.root / ("destination-" + scenario)
        destination.mkdir()
        names = [f"item-{i:04}.bin" for i in range(count)]
        block = bytes(range(256))*4096
        for name in names:
            if not (source / name).exists():
                with (source / name).open("wb") as out:
                    for offset in range(0, size, len(block)):
                        out.write(block[:min(size - offset, len(block))])
        with Session(runner, source, width=100, height=30, places=False) as s:
            s.expect("open transfer source", names[0], "q quit")
            key(s, "a", f"sel {count} ")
            key(s, "c", "Copy selected/focused")
            key(s, str(destination), destination.name)
            def copy():
                ms, output_bytes = key(s, b"\r", f"Copy {count} done")
                return {"ms": ms, "bytes_until_result": output_bytes}
            result[scenario] = timer(s, copy, settle=.3)
            result[scenario].update(files=count, bytes_copied=count * size)
            s.quit()
        assert sorted(f.name for f in destination.iterdir()) == names
        for name in names:
            with (destination/name).open("rb") as copied:
                for offset in range(0, size, len(block)):
                    assert copied.read(len(block)) == block[:min(size - offset, len(block))]
                assert copied.read(1) == b""
    return result


def hosts(runner, runs):
    """Synthetic host workdirs, local stub as the only executable on PATH."""
    commands = runner.root / "commands"
    commands.mkdir()
    stub = commands / "ssh"
    stub.write_text("#!/bin/sh\nprintf 'system=Fixture\\nload=1.0\\nmemory=50%% used\\nstorage=40%% used\\n'\n")
    stub.chmod(0o700)
    count = 1000
    inventory = runner.root / "nodes.json"
    inventory.write_text(json.dumps({"observer_only": True, "servers": [
        {"alias": f"node-{i:05}", "campus_ip": f"site-{i:05}.invalid",
         "role": "Synthetic compute node", "workdir": f"/srv/runs/{i:05}/output"}
        for i in range(count)]}))
    state = runner.root / "state/tersh/places.json"
    state.parent.mkdir(parents=True, exist_ok=True)
    state.write_text(json.dumps([
        {"host": f"node-{i:05}", "identity": f"site-{i:05}.invalid||server",
         "path": f"/srv/runs/{i:05}/output", "pinned": i % 2 == 0, "last_used": i}
        for i in range(count - 64, count)]))
    state.chmod(0o600)
    with Session(runner, "--c", "--cluster-config", inventory, width=120, height=32, path=commands) as s:
        step(s, None, lambda t: "node-00000" in t)
        s.send("P")
        s.expect("no active mock probes", "PAUSED", f"CHK 0/{count}")
        s.send("b")
        s.expect("merged places", f"Places | {count} shown", "Find host/path:", "node-00000")
        def edits():
            added, removed = [], []
            for _ in range(runs):
                added.append(key(s, "n", "Find host/path: n"))
                removed.append(key(s, b"\x7f", "Find host/path:", absent="Find host/path: n"))
            return {"insert": summarize(added), "erase": summarize(removed)}
        result = timer(s, edits)
        key(s, ESC, "q quit", absent="Find host/path:")
        s.quit()
        return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("previous", "candidate", "output"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--files", type=int, default=100000)
    parser.add_argument("--runs", type=int, default=20)
    parser.add_argument("--rounds", type=int, default=4)
    parser.add_argument("--seconds", type=int, default=15)
    parser.add_argument("--cases", nargs="+", choices=["small", "files", "log", "typing", "copy", "hosts"],
                        default=["small", "files", "log", "typing", "copy", "hosts"])
    args = parser.parse_args()
    if not 82 <= args.files <= 999999 or min(args.runs, args.rounds, args.seconds) < 1:
        parser.error("Use 82..999999 files, positive runs, rounds and seconds.")
    bins = {"previous": args.previous.resolve(), "candidate": args.candidate.resolve()}
    def identify(path):
        data = path.read_bytes()
        return {"sha256": hashlib.sha256(data).hexdigest(), "size_bytes": len(data)}

    receipt = {
        "system": [os.uname().sysname, os.uname().release, os.uname().machine],
        "binaries": {k: identify(p) for k, p in bins.items()},
        "parameters": {k: v for k, v in vars(args).items() if not isinstance(v, Path)},
        "scope": ("Local PTY. Key until first matching decoded screen, including driver overhead. "
                  "OS caches not flushed. Darwin task counters cover the child process only, "
                  "not terminal rendering, transport or whole-device power. Missing counters "
                  "are omitted. CPU energy reported by the OS may be coarse for short intervals."),
        "rounds": [], "remote_hosts": False,
    }
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="tersh-paired-") as directory:
        root = Path(directory).resolve()
        fixture = root / "bench"
        if "files" in args.cases:
            fixture.mkdir()
            for i in range(args.files):
                (fixture / f"a{i:06}.txt").touch()
        for i in range(args.rounds):
            order = list(bins) if i % 2 == 0 else list(reversed(bins))
            for label in order:
                if identify(bins[label]) != receipt["binaries"][label]:
                    raise RuntimeError(f"{label} changed during the comparison")
                state = root / f"{label}-{i}"
                state.mkdir()
                runner = Runner(bins[label], state)
                row = {"round": i + 1, "binary": label}
                if "small" in args.cases:
                    row["small"] = small(runner, root, args.runs)
                if "files" in args.cases:
                    row["files"] = files(runner, fixture, args.files, args.runs)
                if "log" in args.cases:
                    row["log"] = reading(runner, root, args.runs, args.seconds)
                if "typing" in args.cases:
                    row["typing"] = typing(runner, root)
                if "copy" in args.cases:
                    row["copy"] = copy_batches(runner, root)
                if "hosts" in args.cases:
                    row["hosts"] = hosts(runner, args.runs)
                row["restored"] = all(r["exit_code"] == 0 and r["restored"]
                                      for r in runner.restorations)
                assert row["restored"] and len(runner.sessions) == len(runner.restorations)
                if identify(bins[label]) != receipt["binaries"][label]:
                    raise RuntimeError(f"{label} changed during the comparison")
                receipt["rounds"].append(row)
                args.output.write_text(json.dumps(receipt, indent=2, sort_keys=True)+"\n")
                print(f"round {i+1} {label} complete", flush=True)
    print(args.output)


if __name__ == "__main__":
    main()
