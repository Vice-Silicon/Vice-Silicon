"""Run the same Direct Metal cell benchmark twice, without rebuilding."""

import argparse
import ctypes
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import statistics
import subprocess
import threading
import time


ROOT = Path(__file__).resolve().parents[3]
ROUTE = Path(__file__).with_name("jail-movement.jsonl")
MIB = 1024 * 1024
MEMORY_LIMIT = 12_288
FRAME_REPORT = re.compile(
    r"per frame \((\d+) presents in .*?; (\d+) draws, (\d+) dispatches"
    r".*?in ExecuteCommandLists ([\d.]+).*?GPU busy ([\d.]+)"
)
GPU_TIMELINE = re.compile(r"([\d.]+) waiting for the next submission")
HOST_FLIGHT = re.compile(r"waiting for the last to land ([\d.]+), preparing ([\d.]+)")
HOST_PHASE = re.compile(r"heap views synced ([\d.]+), uploads ([\d.]+)")
HOST_COPIES = re.compile(r"refreshes of host copies ([\d.]+) MB ([\d.]+) ms")


def windows(path):
    return "Z:" + str(path).replace("/", "\\")


def clone(source, destination):
    subprocess.run(["/bin/cp", "-cR", str(source), str(destination)], check=True)


def footprint_reader():
    libproc = ctypes.CDLL("/usr/lib/libproc.dylib")
    libproc.proc_pid_rusage.argtypes = (ctypes.c_int, ctypes.c_int, ctypes.c_void_p)
    libproc.proc_pid_rusage.restype = ctypes.c_int

    def sample(pid):
        usage = (ctypes.c_uint64 * 12)()
        if libproc.proc_pid_rusage(pid, 0, ctypes.byref(usage)) == 0:
            return usage[9] / MIB
        return 0

    return sample


def load_report(path):
    try:
        return json.loads(path.read_text())
    except (FileNotFoundError, json.JSONDecodeError):
        return {}


def mean_ms(rows, index):
    return round(statistics.fmean(row[index] for row in rows), 3) if rows else None


def means(rows, start, end):
    # The native report owns the exact frame window. Periodic log aggregates
    # use separate counters and are attributable only to interior intervals.
    selected = [(stamp, line) for stamp, line in rows if start is not None and start <= stamp <= end]

    def matches(pattern, marker, min_age=0):
        return [
            tuple(map(float, result.groups()))
            for stamp, line in selected
            if stamp >= start + min_age and marker in line
            and (result := pattern.search(line)) is not None
        ]

    frames = matches(FRAME_REPORT, "victory-d3d12: per frame", 1.4)
    timeline = matches(GPU_TIMELINE, "victory-d3d12: GPU timeline per frame", 1.4)
    flight = matches(HOST_FLIGHT, "host submissions in flight per frame:", 6)
    phases = matches(HOST_PHASE, "host preparing per frame by phase,", 6)
    copies = matches(HOST_COPIES, "host preparing copies per frame:", 6)
    count = sum(row[0] for row in frames)

    def weighted(index):
        return round(sum(row[0] * row[index] for row in frames) / count, 3) if count else None

    return {
        "dispatches_per_frame": weighted(2),
        "execute_command_lists_ms_per_frame": weighted(3),
        "gpu_busy_ms_per_frame": weighted(4),
        "gpu_idle_before_submission_ms_per_frame": mean_ms(timeline, 0),
        "host_preparation_per_frame": {
            "waiting_for_previous_submission_ms": mean_ms(flight, 0),
            "preparing_ms": mean_ms(flight, 1),
            "heap_views_synced_ms": mean_ms(phases, 0),
            "uploads_ms": mean_ms(phases, 1),
            "refresh_bytes_copied": round(mean_ms(copies, 0) * 1_000_000) if copies else None,
            "refresh_ms": mean_ms(copies, 1),
        },
        "periodic_sample_counts": {
            "d3d12": len(frames), "gpu_timeline": len(timeline),
            "flight": len(flight), "host_phases": len(phases), "refreshes": len(copies),
        },
    }


def run_one(args, out, seed, base_env, replay, digest, number):
    run = out / f"baseline-{number}"
    run.mkdir()
    prefix = run / "prefix"
    archive = run / "pipeline-archive"
    clone(seed / "prefix", prefix)
    clone(seed / "pipeline-archive", archive)
    report_path = run / "native.json"
    cache = prefix / args.cache_relative
    env = base_env | {
        "WINEPREFIX": str(prefix),
        "VICTORY_PATCH_WIDE_DIR": windows(cache / "wide"),
        "VICTORY_D3D12_PIPELINE_ARCHIVE": str(archive),
        "VICTORY_INPUT_REPLAY": windows(replay),
        "VICTORY_BENCH_OUT": windows(report_path),
    }
    command = [
        "/usr/bin/caffeinate", "-di", str(args.wine), str(args.build / "victory.exe"),
        "run", "--console", "series-s", "--execute", windows(args.exe),
    ]
    print(f"Baseline {number} started in {run}", flush=True)
    rows = []
    peak = 0.0
    begin = time.monotonic()
    last_present = begin
    capture_start = None
    footprint = footprint_reader()
    reason = "game exited before completing the capture"
    status = "hang"
    with (run / "run.log").open("wb") as log:
        process = subprocess.Popen(command, env=env, cwd=args.build, stdout=subprocess.PIPE,
                                   stderr=subprocess.STDOUT, start_new_session=True)

        def drain():
            nonlocal last_present
            remaining = 2 * MIB
            for raw in process.stdout:
                if remaining:
                    log.write(raw[:remaining])
                    remaining = max(0, remaining - len(raw))
                stamp = time.monotonic()
                line = raw.decode(errors="replace")
                if "victory-d3d12: per frame (" in line:
                    last_present = stamp
                if any(token in line for token in (
                    "victory-d3d12: per frame", "victory-d3d12: GPU timeline per frame",
                    "host submissions in flight per frame", "host preparing per frame by phase",
                    "host preparing copies per frame", "VICTORY_BENCH_EXIT_FRAMES reached",
                )):
                    rows.append((stamp, line))

        reader = threading.Thread(target=drain)
        reader.start()
        try:
            while process.poll() is None:
                now = time.monotonic()
                peak = max(peak, footprint(process.pid))
                if capture_start is None and report_path.exists():
                    capture_start = now
                    print(f"Baseline {number} entered its capture window", flush=True)
                if peak > MEMORY_LIMIT:
                    status, reason = "memory_cutoff", f"process exceeded {MEMORY_LIMIT} MiB"
                    break
                if now - last_present > args.hang_seconds or now - begin > args.timeout:
                    reason = "no presents before watchdog deadline" if now - last_present > args.hang_seconds else "run deadline exceeded"
                    break
                time.sleep(0.25)
        finally:
            if process.poll() is None:
                try:
                    os.killpg(process.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()
            reader.join()
    end = time.monotonic()
    native = load_report(report_path)
    measured = native.get("world_frames", 0)
    fps = native.get("frame_ms", {})
    warmup = native.get("warmup_frames")
    if process.returncode == 0 and measured == args.frames and not native.get("device_removed"):
        status, reason = "completed", None
    elif status != "memory_cutoff" and process.returncode not in (0, -signal.SIGTERM, -signal.SIGKILL):
        reason = f"game exited early with status {process.returncode}"
    native_hash = native.get("input_script_sha256")
    summary = {
        "status": status, "reason": reason, "peak_process_memory_mib": round(peak, 1),
        "frames": measured, "warmup_world_frames_elapsed": warmup,
        "requested_warmup_frames": args.warmup, "replay_sha256": digest,
        "replay_hash_matches": native_hash == digest if native_hash else None,
        "movement_window_aligned": warmup == args.warmup if warmup is not None else None,
        "median_frame_ms": fps.get("median"), "p95_frame_ms": fps.get("p95"),
        "rendered_fps": round(1000 / fps["avg"], 3) if fps.get("avg") else None,
        "draws_per_frame": native.get("draws", {}).get("avg"),
        "black_frames": native.get("black_frames"),
        "device_removed": native.get("device_removed"),
        **means(rows, capture_start, end),
    }
    # Keep the native report embedded in the single per-run summary.
    summary["native_report"] = native
    (run / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    if report_path.exists():
        report_path.unlink()
    print(f"Baseline {number}: {status}. {run / 'summary.json'}", flush=True)
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, required=True, help="title executable")
    parser.add_argument("--wine", type=Path, required=True)
    parser.add_argument("--build", type=Path, required=True, help="installed victory.exe and Metal DLLs")
    parser.add_argument("--prefix", type=Path, required=True, help="existing prewarmed prefix with cell save")
    parser.add_argument("--archive", type=Path, required=True, help="existing Metal pipeline archive")
    parser.add_argument("--out", type=Path, required=True, help="new directory on the same APFS volume as the prefix")
    parser.add_argument("--cache-relative", type=Path, default=Path("drive_c/users/crossover/AppData/Local/victory/cache"))
    parser.add_argument("--warmup", type=int, default=450)
    parser.add_argument("--frames", type=int, default=120)
    parser.add_argument("--hang-seconds", type=int, default=90)
    parser.add_argument("--timeout", type=int, default=600)
    args = parser.parse_args()
    for name in ("exe", "wine", "build", "prefix", "archive", "out"):
        setattr(args, name, getattr(args, name).resolve())
    if args.warmup < 1 or not 1 <= args.frames <= 120 or args.timeout < 1 or args.hang_seconds < 1:
        parser.error("warm-up and timeouts must be positive, and frames must be in 1..120")
    if args.out.is_relative_to(ROOT) or args.cache_relative.is_absolute() or ".." in args.cache_relative.parts:
        parser.error("output must be outside the repo and cache-relative must be inside the prefix")
    for item in (args.exe, args.wine, args.build / "victory.exe", args.build / "d3d12.dll",
                 args.build / "dxgi.dll", args.prefix / args.cache_relative / "wide", args.archive):
        if not item.exists():
            parser.error(f"missing {item}")
    args.out.mkdir(parents=True, exist_ok=False)
    seed = args.out / "seed"
    seed.mkdir()
    clone(args.prefix, seed / "prefix")
    clone(args.archive, seed / "pipeline-archive")
    replay = args.out / "movement.jsonl"
    entries = [json.loads(l) for l in ROUTE.read_text().splitlines() if l and not l.startswith("#")]
    for entry in entries:
        for key in ("from", "to"):
            entry[key] += args.warmup
    replay.write_text("".join(json.dumps(entry) + "\n" for entry in entries))
    digest = hashlib.sha256(replay.read_bytes()).hexdigest()
    env = {k: v for k, v in os.environ.items() if not k.startswith("VICTORY_")}
    for line in (ROOT / "tools/macos/sets/16gb.txt").read_text().splitlines():
        if line and not line.startswith("#"):
            key, value = line.split("=", 1)
            env[key] = value
    env.update({
        "WINEDEBUG": "-all", "WINEDLLOVERRIDES": "mscoree,mshtml=;winedbg.exe=d;d3d12,dxgi=n;d3d12core=b",
        "ROSETTA_ADVERTISE_AVX": "1", "NO_COLOR": "1",
        "RUST_LOG": (
            "warn,victory_gpu::host=info,victory_gpu::host::flight=info,"
            "victory_hle::modules::fidelityfx=info,victory_hle::modules::gameinput=info,"
            "victory_hle::modules::gameinput_script=info"
        ),
        "VICTORY_KEYS": "2-170/1:Enter", "VICTORY_SKIP_CPU_CHECK": "1",
        "VICTORY_HOST": "metal", "VICTORY_OUTPUT": "1920x1080",
        "VICTORY_METALFX": "1", "VICTORY_FRAMEGEN": "0",
        "VICTORY_D3D12_ENCODER_ORDER": "chain", "VICTORY_D3D12_PROFILE": "0",
        "VICTORY_SYNC_EARLY": "1", "VICTORY_PREP_AHEAD": "ranges", "VICTORY_FLIGHT1": "1",
        "VICTORY_LIST_FAST": "1", "VICTORY_PIPELINE_POOL": "1/1", "VICTORY_CLAMP_GROUPS": "1",
        "VICTORY_D3D12_WRITABLE_ALIAS": "1", "VICTORY_D3D12_DISPATCH_BARRIERS": "d3d12",
        "VICTORY_D3D12_GPU_DEBUG": "0", "VICTORY_D3D12_INDIRECT_ENCODERS": "0", "VICTORY_D3D12_LEAN": "2",
        "VICTORY_D3D12_COPY_ENCODERS": "merge", "VICTORY_D3D12_MAX_IN_FLIGHT": "8",
        "VICTORY_TEXTURE_STAGING_MB": "512", "VICTORY_TEXTURE_IDLE_STAGING_MB": "256",
        "VICTORY_D3D12_PIPELINE_ARCHIVE_MB": "2048",
        "VICTORY_BVH_BUILDER": "0", "VICTORY_RAY_SKIP": "activate,shadow",
        "VICTORY_BENCH_WARMUP": str(args.warmup),
        "VICTORY_BENCH_WARM_DRAWS": "500",
        "VICTORY_BENCH_EXIT_FRAMES": str(args.frames),
    })
    (args.out / "settings.json").write_text(json.dumps({
        "environment": {k: v for k, v in sorted(env.items()) if k.startswith("VICTORY_")},
        "replay_sha256": digest,
        "build": str(args.build),
    }, indent=2) + "\n")
    results = [run_one(args, args.out, seed, env, replay, digest, i) for i in (1, 2)]
    for key in ("status", "frames", "warmup_world_frames_elapsed", "movement_window_aligned",
                "replay_hash_matches", "median_frame_ms", "p95_frame_ms", "rendered_fps",
                "draws_per_frame", "dispatches_per_frame", "gpu_busy_ms_per_frame",
                "gpu_idle_before_submission_ms_per_frame", "peak_process_memory_mib"):
        print(key, *(r[key] for r in results), sep="\t")
    return 0 if all(r["status"] == "completed" and r["movement_window_aligned"]
                    and r["replay_hash_matches"] for r in results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
