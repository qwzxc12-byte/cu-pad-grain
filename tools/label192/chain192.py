"""Run a plan of synthetic-then-real trainings one after another.

Usage: chain192.py PLAN.json. Each plan item is {"name": ..., "s_args": [...], "r_args": [...]}. The R stage starts
from runs/<name>-S/best.pt. Finished stages (summary.json present) are skipped so the chain can be restarted.
"""
import json
import subprocess
import sys
from pathlib import Path

from common192 import ROOT

TRAIN = Path(__file__).resolve().parent / "train192.py"


def stage(name, args):
    if (ROOT / "runs" / name / "summary.json").exists():
        return 0
    (ROOT / "logs").mkdir(exist_ok=True)
    with (ROOT / "logs" / f"{name}.log").open("w", encoding="utf-8") as log:
        return subprocess.run([sys.executable, "-X", "utf8", str(TRAIN), name, *args], stdout=log, stderr=subprocess.STDOUT).returncode


def main():
    plan = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
    for item in plan:
        s_name, r_name = item["name"] + "-S", item["name"] + "-R"
        code = stage(s_name, ["--data", "synthetic", *item["s_args"]])
        print(s_name, "exit", code, flush=True)
        if code:
            continue
        code = stage(r_name, ["--data", "real", "--start", str(ROOT / "runs" / s_name / "best.pt"), *item["r_args"]])
        print(r_name, "exit", code, flush=True)


if __name__ == "__main__":
    main()
