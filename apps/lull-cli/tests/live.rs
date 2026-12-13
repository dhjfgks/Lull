use std::process::Command;

#[test]
fn live_snapshot_is_valid_json() {
    let output = Command::new(env!("CARGO_BIN_EXE_lullmon"))
        .output()
        .unwrap();
    assert!(output.status.success());
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let pressure = &json["memory_pressure"];
    if pressure["status"] == "available" {
        assert!(matches!(
            pressure["value"].as_str(),
            Some("normal" | "warning" | "critical")
        ));
    } else {
        assert!(pressure["status"].is_string() && pressure["value"].is_null());
    }
    for field in ["in", "out"] {
        assert!(json["swap_pages"]["value"][field].is_u64());
    }
    let links = json["interfaces"]["value"].as_array().unwrap();
    let local = links.iter().find(|i| i["loopback"] == true).unwrap();
    assert!(local["rx_bytes"].is_u64());
    assert!(local["bytes_per_second"]["value"]["tx"].is_number());
    let cpu = &json["cpu_percent"]["value"];
    assert!(!cpu["cores"].as_array().unwrap().is_empty());
    let total = &cpu["total"];
    assert!(
        (total["busy"].as_f64().unwrap() + total["idle"].as_f64().unwrap() - 100.).abs() < 1e-8
    );
    assert!(json["memory_bytes"]["total"]["value"].as_u64().unwrap() > 0);
}

#[test]
fn reject_invalid_intervals() {
    for arg in ["0", "61", "-1", "NaN"] {
        let output = Command::new(env!("CARGO_BIN_EXE_lullmon"))
            .arg(arg)
            .output()
            .unwrap();
        assert!(!output.status.success());
    }
}

#[test]
fn explicit_process_report_filters_and_sorts() {
    let out = Command::new(env!("CARGO_BIN_EXE_lullmon"))
        .args([
            "processes",
            "1",
            "--search",
            "LULLMON",
            "--sort",
            "memory",
            "--limit",
            "1",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let rows = j["processes"]["value"]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert!(
        rows[0]["name"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("lullmon")
    );
    assert!(rows[0]["physical_footprint_bytes"].as_u64().unwrap() > 0);
    assert!(rows[0].get("argv").is_none());
}

#[test]
fn disk_report_separates_volume_and_driver_stats() {
    let out = Command::new(env!("CARGO_BIN_EXE_lullmon"))
        .arg("disk")
        .output()
        .unwrap();
    assert!(out.status.success());
    let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(j["data_volume"]["value"]["total_bytes"].as_u64().unwrap() > 0);
    assert!(j["driver_bytes_per_second"]["status"].is_string());
}

#[test]
fn invalid_report_options_fail() {
    for args in [
        ["processes", "--limit", "0"],
        ["processes", "--sort", "unknown"],
        ["disk", "--search", "abc"],
    ] {
        assert!(
            !Command::new(env!("CARGO_BIN_EXE_lullmon"))
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
}

#[test]
fn hardware_has_independent_statuses() {
    let output = Command::new(env!("CARGO_BIN_EXE_lullmon"))
        .arg("hardware")
        .output()
        .unwrap();
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    for field in [
        "battery_percent",
        "battery_absolute_watts",
        "cpu_mean_c",
        "gpu_mean_c",
        "system_watts",
        "fan_count",
        "first_fan_rpm",
        "cpu_watts",
        "gpu_watts",
        "gpu_driver_percent",
        "gpu_system_bytes",
        "gpu_active_estimated_mhz",
        "ane_power_state",
        "ane_activity_percent",
    ] {
        let metric = &report[field];
        assert!(metric["status"].is_string());
        if metric["status"] == "available" {
            assert!(metric["value"].is_number());
        } else {
            assert!(metric["value"].is_null())
        }
    }
    assert_eq!(report["ane_activity_percent"]["status"], "Unsupported");
}

#[test]
fn power_fields_keep_units_and_types() {
    let output = Command::new(env!("CARGO_BIN_EXE_lullmon"))
        .args(["hardware", "2"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    for field in ["battery_charging", "battery_external"] {
        let metric = &report[field];
        if metric["status"] == "available" {
            assert!(metric["value"].is_boolean())
        } else {
            assert!(metric["status"].is_string() && metric["value"].is_null())
        }
    }
    if let Some(v) = report["battery_percent"]["value"].as_f64() {
        assert!((0.0..=100.).contains(&v))
    }
    if let Some(v) = report["thermal_state"]["value"].as_str() {
        assert!(matches!(v, "Nominal" | "Fair" | "Serious" | "Critical"))
    }
    if report["fan_count"]["value"].as_u64().unwrap_or(0) == 0 {
        assert!(report["first_fan_rpm"]["value"].is_null())
    }
    for field in ["cpu_watts", "gpu_watts"] {
        if let Some(v) = report[field]["value"].as_f64() {
            assert!(v > 0.)
        }
    }
}
