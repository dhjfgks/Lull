//! Optional reports: never include process names in the default system snapshot.
use crate::reading;
use lull_core::{DiskBaseline, ProcessBaseline, rank};
use lull_macos::Host;
use lull_model::{Order, Processes, Throughput};
use serde_json::{Value, json};
use std::time::Duration;

const USAGE: &str = "usage: lullmon processes [1..60] [--sort cpu|memory|read|write] [--search NAME_OR_PID] [--limit 1..10000] | lullmon disk [1..60]";

#[derive(Default)]
struct Query {
    order: Order,
    search: String,
    limit: usize,
}

fn throughput(r: Throughput) -> Value {
    json!({"read":r.read,"write":r.write})
}

fn report(scan: Processes, q: &Query) -> Value {
    let mut order = Vec::new();
    rank(&scan, q.order, &q.search, &mut order);
    let matched = order.len();
    let rows = order
        .into_iter()
        .take(q.limit)
        .map(|i| {
            let p = &scan.rows[i];
            json!({
                "pid":p.pid,"ppid":p.ppid,"pgid":p.pgid,"name":p.name,"start_unix_us":p.start_unix_us,"state_code":p.state,
                "continuous_ns":p.stamp.continuous.as_nanos(),"cpu_ns":p.cpu_ns,
                "cpu_percent":reading(p.cpu_percent,Value::from),"threads":p.threads,
                "physical_footprint_bytes":p.footprint,
                "disk_bytes":{"read":p.io.read,"written":p.io.written},
                "disk_bytes_per_second":reading(p.throughput,throughput)
            })
        })
        .collect::<Vec<_>>();
    json!({"accessible":scan.rows.len(),"denied":scan.denied,"exited":scan.gone,"failed":scan.failed,
        "first_error":scan.first_error.map(|e|format!("{e:?}")),"matched":matched,"rows":rows})
}

pub fn run(args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut args = args.peekable();
    let processes = args.next().as_deref() == Some("processes");
    let seconds = if args.peek().is_some_and(|s| !s.starts_with("--")) {
        args.next()
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|n| (1..=60).contains(n))
            .ok_or(USAGE)?
    } else {
        1
    };
    let mut q = Query {
        limit: 20,
        ..Default::default()
    };
    while let Some(arg) = args.next() {
        if !processes {
            return Err(USAGE.into());
        }
        let v = args.next().ok_or(USAGE)?;
        match arg.as_str() {
            "--sort" => {
                q.order = match v.as_str() {
                    "cpu" => Order::Cpu,
                    "memory" => Order::Memory,
                    "read" => Order::Read,
                    "write" => Order::Write,
                    _ => return Err(USAGE.into()),
                }
            }
            "--search" => q.search = v,
            "--limit" => {
                q.limit = v
                    .parse()
                    .ok()
                    .filter(|n| (1..=10000).contains(n))
                    .ok_or(USAGE)?
            }
            _ => return Err(USAGE.into()),
        }
    }
    let host = Host::new().map_err(|e| format!("host: {e:?}"))?;
    let period = Duration::from_secs(seconds);
    let output = if processes {
        let mut base = ProcessBaseline::default();
        let first = base.sample(host.processes(), period);
        if let Err(e) = first {
            return Err(format!("initial process scan: {e:?}"));
        }
        drop(first);
        std::thread::sleep(period);
        let sample = base.sample(host.processes(), period);
        json!({"processes":reading(sample,|s|report(s,&q))})
    } else {
        let mut base = DiskBaseline::default();
        let start = host.stamp();
        let _ = base.sample(start, &lull_macos::devices(), period);
        std::thread::sleep(period);
        let now = host.stamp();
        let devices = lull_macos::devices();
        let rates = base.sample(now, &devices, period);
        json!({"continuous_ns":now.continuous.as_nanos(),
            "data_volume":reading(lull_macos::capacity(),|c|json!({"filesystem":c.filesystem,"total_bytes":c.total,
                "used_bytes":c.used,"available_bytes":c.available})),
            "drivers":reading(devices,|v|Value::Array(v.into_iter().map(|(id,io)|json!({"registry_id":id,
                "read_bytes":io.read,"written_bytes":io.written})).collect())),
            "driver_bytes_per_second":reading(rates,throughput)})
    };
    println!("{output}");
    Ok(())
}
