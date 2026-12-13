"""Summarize raw per-window data, excluding startup from each steady series."""
import csv
import statistics as stats
from pathlib import Path
import sys

root=Path(sys.argv[1])
def rows(path):
    with path.open() as f:
        return list(csv.DictReader(f))

def summarize(tag, data):
    x=lambda field:[float(r[field]) for r in data]
    dt=sum(x('seconds'))
    cpu=sum(x('cpu_ms'))/dt/10
    fp=[float(data[0]["start_bytes"])] + x("end_bytes")
    slope=stats.linear_regression(range(len(fp)),fp).slope
    jump=sum(b>a for a,b in zip(fp,fp[1:]))
    print(tag,len(data), f"{dt:.2f}s CPU {cpu:.5f}% max {max(x('cpu_pct')):.5f}%"
        f" footprint {fp[0]:.0f} -> {fp[-1]:.0f} min {min(fp):.0f} max {max(fp):.0f}"
        f" slope {slope:.1f} B/interval up {jump} pkg {sum(x('package_idle')):.0f}"
        f" irq {sum(x('interrupt')):.0f} ({sum(x('interrupt'))/dt:.4f}/s)"
        f" max_irq/s {max(x('interrupt_per_s')):.4f} sleep_s {sum(x('wall_s'))-dt:.4f}")

cold_paths=sorted(root.glob("cold*.csv"),key=lambda p:int(p.stem[4:]) if p.stem[4:].isdigit() else 999)
if cold_paths:
    cold=[rows(p) for p in cold_paths]
    for phase in [0,1]:
        group=[r[phase] for r in cold]
        print(group[0]['phase'], [(r['cpu_pct'],r['interrupt']) for r in group])
for tag,n in [('hardware30',30),('hardware60',60),('tray',3)]:
    path=root/(tag+".csv")
    if not path.exists(): continue
    data=rows(path)[1:]
    if not data: continue
    summarize(tag,data)
    if len(data)!=n: print('INCOMPLETE')
    if len(data)>10: summarize(tag+" after 10m",data[10:])
    state_path=root/(tag+'-state.csv')
    if state_path.exists():
        states=rows(state_path)
        print("state checks",len(states),{k:sum(int(r[k]) for r in states) for k in ['onscreen','front','sampler']})
        assert all(r['pid']==data[0]['pid'] for r in states)
    else:
        print("state checks MISSING")
if not cold_paths:
    times={}
    for path in sorted(root.glob("b?-*.csv")):
        data=rows(path)[1:]
        summarize(path.stem,data)
        seen=set()
        for line in path.with_suffix(".log").read_text().splitlines():
            if not line.startswith("bench "): continue
            _,group,value=line.split()
            if group in seen and value!="off": times.setdefault(group,[]).append(int(value))
            seen.add(group)
    for k,ns in times.items():
        print(k,len(ns),"steady thread us median,max",stats.median(ns)/1e3,max(ns)/1e3)
