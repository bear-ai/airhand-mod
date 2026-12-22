"""Export a clean platform source tree to a new directory outside this checkout."""
import argparse
from pathlib import Path
import shutil
import subprocess

root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("platform", choices=["windows", "macos", "web"])
parser.add_argument("destination", type=Path)
args = parser.parse_args()
out = args.destination.resolve()
if out == root or root in out.parents or out.exists():
    parser.error("Choose a new directory outside the checkout")
out.mkdir(parents=True)
if (root / ".git").exists():
    paths = [Path(s) for s in subprocess.check_output(
        ["git", "ls-files", "-z"], cwd=root).decode().split("\0") if s]
else:
    paths = [p.relative_to(root) for p in root.rglob("*") if p.is_file()
             and not set(p.parts).intersection({"target","node_modules","dist",".git",".env","data-private"})]

def copy(src, dst):
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, dst)

for path in paths:
    if path.parts[0] != "variants":
        copy(root / path, out / path)
for path in paths:
    if path.parts[:2] == ("variants", args.platform):
        copy(root / path, out / Path(*path.parts[2:]))
if args.platform != "windows":
    (out / "client/src/lib/hevc-bundle.ts").unlink(missing_ok=True)
