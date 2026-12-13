"""Balanced leave-one-out runs with the bench-isolation feature only."""
import os
from pathlib import Path
import plistlib
import shutil
import subprocess as sp
import sys
from quiet import APP, measure

out=Path(sys.argv[1]).resolve()
out.mkdir(parents=True,exist_ok=False)
# Preserve the signed baseline AND the normal target/release/lull-ui used for --quit.
sp.run(["cargo","build","-p","lull-ui","--release","--locked","--features",
        "lull-macos/bench-isolation","--target-dir","target/quiet-build"],check=True)
bundle=out/"Lull.app"
app=bundle/"Contents/MacOS/Lull"
app.parent.mkdir(parents=True)
shutil.copy(APP.parents[1]/"Info.plist",bundle/"Contents")
info_path = bundle/"Contents/Info.plist"
with info_path.open("rb") as f:
    info = plistlib.load(f)
info["CFBundleIdentifier"] = "local.dev.lull.isolation"
info["CFBundleName"] = "Lull Isolation"
with info_path.open("wb") as f:
    plistlib.dump(info, f)
shutil.copy("target/quiet-build/release/lull-ui",app)
sp.run(["codesign","--force","--sign","-",bundle],check=True)
sp.run(["codesign","--verify","--strict",bundle],check=True)
cases={"full":"", "cpu":"cpu", "gpu":"gpu", "report":"energy,frequency",
       "smc":"smc", "battery":"battery", "none":"energy,frequency,smc,battery"}
for block,order in enumerate([list(cases),list(reversed(cases))],1):
    for case in order:
        name=f"b{block}-{case}"
        disabled=cases[case].split(",")
        env=dict(os.environ,LULL_BENCH_OFF=cases[case])
        measure(out,name,[("launch",5),("stable",32)],env=env,app=app)
        lines=[x.split()[1:] for x in (out/(name+".log")).read_text().splitlines()
               if x.startswith("bench ")]
        for group in ("cpu","gpu","energy","frequency","battery","smc"):
            entries=[v for k,v in lines if k==group]
            if "smc" in disabled and group in ("cpu","gpu"):
                if entries: raise RuntimeError("Temperature called despite disabled SMC")
                continue
            if len(entries)<3 or any((v=="off")!=(group in disabled) for v in entries):
                raise RuntimeError(f"Check {name} {group}: {entries}")
