"""Observe actual foreground and worker state alongside quiet.py."""
from pathlib import Path
from datetime import datetime
import sys
import time
import subprocess as sp
import csv
out = Path(sys.argv[1])
bin=Path("target/quiet-state")
if not bin.exists():
    sp.run(["clang","-fobjc-arc","scripts/quiet-state.m","-framework","Foundation","-framework","AppKit","-framework","ApplicationServices","-o",str(bin)],check=True)
for tag,count in [("hardware30",30),("hardware60",60),("tray",3)]:
    path=out/(tag+".csv")
    # hardware60.csv only appears after the 30-minute run finishes.
    deadline=time.monotonic()+(2700 if tag=="hardware60" else 300)
    while True:
        if path.exists():
            with path.open() as source:
                first=next(csv.DictReader(source),None)
            if first:
                break
        if time.monotonic()>deadline:
            raise RuntimeError("Missing launch row: "+tag)
        time.sleep(3)
    if time.time()-datetime.fromisoformat(first["end_local"]).timestamp()>45:
        raise RuntimeError("Observer started too late")
    with (out/(tag+"-state.csv")).open("x") as log:
        sp.run(["target/quiet-state",first["pid"],str(count)],stdout=log,check=True)
    print(tag,"complete",flush=True)
