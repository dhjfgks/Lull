//! Two-point diagnostic; unavailable readings are explicit, never fabricated zeros.
mod activity;
use lull_core::Baseline;
use lull_macos::Host;
use lull_model::{Load, Metric, Pressure};
use serde_json::{Value, json};
use std::time::Duration;

fn reading<T>(metric: Metric<T>, encode: impl FnOnce(T) -> Value) -> Value {
    match metric {
        Ok(value) => json!({"status":"available","value":encode(value)}),
        Err(e) => json!({"status":format!("{e:?}"),"value":null}),
    }
}
fn load(v: Load) -> Value {
    json!({"busy":v.busy,"user":v.user,"system":v.system,"idle":v.idle,"nice":v.nice})
}

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1).peekable();
    if matches!(args.peek().map(String::as_str), Some("processes" | "disk")) {
        return activity::run(args);
    }
    let hardware = args.next_if(|s| s == "hardware").is_some();
    let seconds = args
        .next()
        .as_deref()
        .unwrap_or("1")
        .parse::<u64>()
        .unwrap_or_default();
    if !(1..=60).contains(&seconds) || args.next().is_some() {
        return Err("usage: lullmon [hardware] [1..60]".into());
    }
    let period = Duration::from_secs(seconds);
    let host = Host::new().map_err(|e| format!("host: {e:?}"))?;
    if hardware {
        let mut sampler = lull_macos::HardwareSampler::default();
        sampler.sample(host.stamp(), period);
        std::thread::sleep(period);
        let h = sampler.sample(host.stamp(), period);
        println!(
            "{}",
            json!({
                "sources":{
                    "thermal_state":"NSProcessInfo.thermalState",
                    "battery":"IOPowerSources/InternalBattery",
                    "battery_absolute_watts":"IOPowerSources Current × Voltage (fallback AppleSmartBattery/Voltage)",
                    "cpu_mean_c":"AppleSMC/Tp (available M2 sensors)",
                    "gpu_mean_c":"AppleSMC/Tg (available M2 sensors)",
                    "system_watts":"AppleSMC/PSTR",
                    "fan_count":"AppleSMC/FNum",
                    "first_fan_rpm":"AppleSMC/F0Ac",
                    "cpu_watts":"IOReport/Energy Model/CPU Energy (mJ)",
                    "gpu_watts":"IOReport/Energy Model/GPU Energy (nJ)",
                    "gpu_driver_percent":"IORegistry/IOAccelerator/PerformanceStatistics/Device Utilization %",
                    "gpu_system_bytes":"IORegistry/IOAccelerator/PerformanceStatistics/In use system memory",
                    "gpu_active_estimated_mhz":"IOReport/GPUPH + IORegistry/pmgr/voltage-states9",
                    "ane_power_state":"IORegistry/H11ANEIn/IOPowerManagement/CurrentPowerState"
                },
                "thermal_state":reading(h.thermal,|v|Value::from(format!("{v:?}"))),
                "battery_percent":reading(h.battery.and_then(|b|b.percent),Value::from),
                "battery_charging":reading(h.battery.and_then(|b|b.charging),Value::from),
                "battery_external":reading(h.battery.and_then(|b|b.external),Value::from),
                "battery_absolute_watts":reading(h.battery.and_then(|b|b.watts_abs),Value::from),
                "cpu_mean_c":reading(h.sensors.and_then(|s|s.cpu_mean_c),Value::from),
                "gpu_mean_c":reading(h.sensors.and_then(|s|s.gpu_mean_c),Value::from),
                "system_watts":reading(h.sensors.and_then(|s|s.system_watts),Value::from),
                "fan_count":reading(h.sensors.and_then(|s|s.fan_count),Value::from),
                "first_fan_rpm":reading(h.sensors.and_then(|s|s.first_fan_rpm),Value::from),
                "cpu_watts":reading(h.cpu_watts,Value::from),
                "gpu_watts":reading(h.gpu_watts,Value::from),
                "gpu_driver_percent":reading(h.gpu_driver_percent,Value::from),
                "gpu_system_bytes":reading(h.gpu_system_bytes,Value::from),
                "gpu_active_estimated_mhz":reading(h.gpu_active_mhz,Value::from),
                "ane_power_state":reading(h.ane_power_state,Value::from),
                "ane_activity_percent":reading(h.ane_activity_percent,Value::from)
            })
        );
        return Ok(());
    }
    let mut baseline = Baseline::default();
    let _ = baseline.sample(host.stamp(), host.ticks(), period);
    let mut interfaces = lull_macos::Interfaces::default();
    let mut net = lull_core::NetworkBaseline::default();
    let _ = net.sample(host.stamp(), interfaces.read(), period);
    std::thread::sleep(period);
    let stamp = host.stamp();
    let cpu = baseline.sample(stamp, host.ticks(), period);
    let network = net.sample(host.stamp(), interfaces.read(), period);
    let memory = host.memory();
    let report = json!({
        "continuous_ns":stamp.continuous.as_nanos(),
        "cpu_percent":reading(cpu,|c|json!({
            "interval_ms":c.interval.as_secs_f64()*1000.,
            "total":load(c.total),
            "cores":c.cores.into_iter().map(|v|reading(v,load)).collect::<Vec<_>>()
        })),
        "interfaces":reading(network,|links|Value::Array(links.into_iter().map(|t|{
            let i=t.interface;
            let c=i.counters;
            json!({"name":i.name,"index":i.index,"up":i.up,"loopback":i.loopback,
                "rx_bytes":c.rx_bytes,"tx_bytes":c.tx_bytes,"rx_packets":c.rx_packets,"tx_packets":c.tx_packets,
                "rx_errors":c.rx_errors,"tx_errors":c.tx_errors,
                "bytes_per_second":reading(t.bytes_per_second,|r|json!({"rx":r.down,"tx":r.up,"interval_ms":r.interval.as_secs_f64()*1000.}))})
        }).collect())),
        "memory_pressure":reading(memory.pressure,|level|Value::from(match level {
            Pressure::Normal=>"normal", Pressure::Warning=>"warning", Pressure::Critical=>"critical",
        })),
        "swap_pages":reading(memory.vm.as_ref().map_err(|e|*e),|vm|json!({
            "in":vm.swap_in_pages,"out":vm.swap_out_pages
        })),
        "memory_bytes":{
            "total":reading(memory.total,Value::from),
            "vm":reading(memory.vm,|v|json!({"page_size":v.page_size,"free":v.free,"speculative":v.speculative,
                "active":v.active,"inactive":v.inactive,"wired":v.wired,"compressed":v.compressed,"purgeable":v.purgeable})),
            "swap":reading(memory.swap,|s|json!({"total":s.total,"used":s.used}))
        }
    });
    println!("{report}");
    Ok(())
}
