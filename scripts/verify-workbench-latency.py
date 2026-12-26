"""Measure local PTY interactions on temporary files, with no configured hosts.

python3 scripts/verify-workbench-latency.py target/release/tersh output.json
Uses the standard library and the existing ASCII SSH-profile screen decoder.
"""
import argparse
import ctypes
import json
import math
import os
from pathlib import Path
import runpy
import select
import statistics
import tempfile
import time


pty_tools = runpy.run_path(str(Path(__file__).with_name("verify-product-pty.py")))
Runner, Session = pty_tools["Runner"], pty_tools["Session"]


# Darwin sys/resource.h rusage_info_v6. The first 12 64-bit slots are
# identical in v0, including two words for the UUID. Use extra space for
# reserved fields and explicitly fall back on older systems.
def sample(pid):
    """Read only the fixture child. No global sampler or privileged process."""
    if os.uname().sysname != "Darwin":
        return {}
    lib = ctypes.CDLL(None, use_errno=True)
    data = (ctypes.c_uint64 * 64)()
    v6 = lib.proc_pid_rusage(pid, 6, ctypes.byref(data)) == 0
    if not v6 and lib.proc_pid_rusage(pid, 0, ctypes.byref(data)) != 0:
        raise OSError(ctypes.get_errno(), "cannot sample test subprocess")
    scale = (ctypes.c_uint32 * 2)()
    if lib.mach_timebase_info(ctypes.byref(scale)) != 0 or not scale[1]:
        raise OSError("cannot determine the Mach timebase")
    ticks = data[2] + data[3]
    counters = {"interrupt_wakeups": data[5], "cpu_ticks": ticks,
                "cpu_ms": ticks * scale[0] / scale[1] / 1e6,
                "rss_bytes": data[8], "footprint_bytes": data[9]}
    if v6:
        counters["peak_footprint_bytes"] = data[30]
        if data[31]:
            counters["instructions"] = data[31]
            counters["cycles"] = data[32]
        # No entry if the kernel has never reported energy for this process.
        if data[42]:
            counters["cpu_energy_nj"] = data[42]
    return counters


def counter_delta(before, after):
    return {name: after[name] - before[name] for name in before.keys() & after.keys()
            if not name.endswith("_bytes")}


def step(session, keys, ready):
    start = time.perf_counter()
    if keys is not None:
        session.send(keys)
    deadline = start + 30
    count = 0
    while True:
        remaining = deadline - time.perf_counter()
        if remaining <= 0 or not select.select([session.master], [], [], remaining)[0]:
            raise AssertionError(f"No response to {keys!r}\n{session.screen.text}")
        data = os.read(session.master, 65536)
        if not data:
            raise AssertionError("early TUI exit")
        count += len(data)
        session.screen.feed(data)
        if ready(session.screen.text):
            return (time.perf_counter() - start) * 1000, count


def summarize(samples):
    times = sorted(ms for ms, _ in samples)
    return {"n": len(times), "median_ms": round(statistics.median(times), 3),
            "p95_ms": round(times[math.ceil(.95 * len(times)) - 1], 3)}


def interactions(runner, n, runs):
    directory = runner.root / "files"
    directory.mkdir()
    for i in range(n):
        (directory / f"a{i:06}.txt").touch()
    filters, erase, moves = [], [], []
    with Session(runner, directory, width=100) as s:
        s.expect("file list", "a000000.txt", "q quit", timeout=60)
        s.send("/")
        s.expect("open filter", "Filter  ", "Enter apply")
        for _ in range(runs):
            filters.append(step(s, "a", lambda t: "Filter  a" in t))
            erase.append(step(s, b"\x7f", lambda t: "Filter  a" not in t and "Filter  " in t))
        step(s, "a", lambda t: "Filter  a" in t)
        apply_ms, _ = step(s, b"\r", lambda t: "q quit" in t and "a000000.txt" in t
                           and "Enter apply" not in t and "Loading directory" not in t)
        s.send(" ")
        s.expect("mark first", "sel 1")
        for _ in range(runs):
            moves.append(step(s, "j", lambda t: ">   a000001.txt" in t))
            moves.append(step(s, "k", lambda t: ">*  a000000.txt" in t))
        s.read(.25)
        # A monotone sequence gives a unique final selection. Include trailing
        # preview output when counting bytes, but stop the timer at the selection.
        steps = min(81, n - 1)
        burst_ms, burst_bytes = step(s, "j" * steps, lambda t: f">   a{steps:06}.txt" in t)
        burst_bytes += len(s.read(.25))
        s.quit()
    return {"entries": n, "type_common_letter": summarize(filters),
            "backspace": summarize(erase), "apply_ms_single_sample": round(apply_ms, 3),
            "move_with_one_mark": summarize(moves), "burst": {
                "keys": steps, "ms": round(burst_ms, 3), "bytes": burst_bytes}}


def idle(session, seconds):
    session.read(.5)
    start = sample(session.process.pid)
    output = session.read(seconds)
    end = sample(session.process.pid)
    return {"seconds": seconds, "terminal_bytes": len(output),
            **counter_delta(start, end)}


def logs(runner, seconds):
    path = runner.root / "steady.log"
    path.write_text("".join(f"event-{i:04} stable line\n" for i in range(2000)))
    with Session(runner, path) as s:
        s.expect("preview", "event-0000")
        result = {"preview": idle(s, seconds)}
        s.send("L")
        s.expect("following", "Log | following", "event-1999")
        result["following"] = idle(s, seconds)
        s.send(" ")
        s.expect("paused", "Log | paused")
        result["paused"] = idle(s, seconds)
        with path.open("a") as stream:
            stream.write("catch-up sentinel\n")
        s.send(" ")
        s.expect("resumed", "Log | following", "catch-up sentinel")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--files", type=int, default=100000)
    parser.add_argument("--runs", type=int, default=20)
    parser.add_argument("--seconds", type=int, default=20)
    args = parser.parse_args()
    if args.files < 2 or args.runs < 1 or args.seconds < 1:
        parser.error("at least 2 files, 1 run and 1 second required")
    with tempfile.TemporaryDirectory(prefix="tersh-workbench-") as root:
        runner = Runner(args.binary, Path(root).resolve())
        result = {"platform": os.uname().sysname, "binary": runner.binary,
                  "scope": "Local PTY, OS cache warm. Key to first decoded expected state, "
                           "including Python and PTY overhead. Darwin v6 reports CPU energy "
                           "attributed to the process where supported. No whole-device power "
                           "measurement. No remote hosts.",
                  "interactions": interactions(runner, args.files, args.runs)}
        print(json.dumps(result["interactions"]), flush=True)
        result["idle"] = logs(runner, args.seconds)
        result["terminal_restorations"] = runner.restorations
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(json.dumps(result, indent=2) + "\n")
        print(json.dumps(result["idle"]))


if __name__ == "__main__":
    main()
