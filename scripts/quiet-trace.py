"""Short, PID-scoped local Instruments recordings. Do not share raw traces."""
from pathlib import Path
import subprocess as sp
import sys
import time
from quiet import APP, QUIT

out = Path(sys.argv[1]).resolve()
out.mkdir(exist_ok=False, parents=True)
for kind in ("templates", "instruments"):
    with (out/(kind+".txt")).open("x") as stream:
        sp.run(["xcrun","xctrace","list",kind],stdout=stream,check=True)
templates=(out/"templates.txt").read_text().splitlines()
wanted=["Energy Log","Power Profiler","Time Profiler","System Trace","Allocations","Idle Wakeups"]
for mode in ("hardware","tray"):
    if sp.run(["pgrep","-x","Lull|lull-ui"],stdout=sp.DEVNULL).returncode!=1:
        raise RuntimeError("Exit Lull first")
    with (out/(mode+".log")).open("x") as log:
        proc=sp.Popen([APP]+(["--hardware"] if mode=="hardware" else []),stdout=log,stderr=log)
        try:
            time.sleep(6)
            for template in wanted:
                if template not in templates:
                    print(template,"not listed",flush=True)
                    continue
                if proc.poll() is not None:
                    raise RuntimeError("Lull stopped")
                name=mode+"-"+template.replace(" ","-")
                trace=out/(name+".trace")
                with (out/(name+".log")).open("x") as output:
                    sp.run(["target/quiet-state",str(proc.pid),"1"],stdout=output,check=True)
                    try:
                        rc=sp.run(["xcrun","xctrace","record","--no-prompt","--template",template,
                            "--attach",str(proc.pid),"--time-limit","15s","--output",trace],
                            stdout=output,stderr=sp.STDOUT,timeout=60).returncode
                    except sp.TimeoutExpired:
                        print(name,"record TIMEOUT 60s",flush=True)
                        continue
                    print(name,proc.pid,"record",rc,flush=True)
                    if trace.exists():
                        try:
                            rc=sp.run(["xcrun","xctrace","export","--input",trace,"--toc",
                                "--output",out/(name+".xml")],stdout=output,stderr=sp.STDOUT,timeout=90).returncode
                        except sp.TimeoutExpired:
                            print(name,"toc TIMEOUT",flush=True); continue
                        print(name,"toc",rc,flush=True)
        finally:
            if proc.poll() is None:
                sp.run([QUIT,"--quit"],check=True,timeout=10)
            if proc.wait(timeout=15):
                raise RuntimeError("Lull exited abnormally")
