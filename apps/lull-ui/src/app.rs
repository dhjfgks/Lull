use crate::{
    activity::Page,
    dashboard,
    menubar::{Menubar, StatusEvent},
};
use cpui::{App, AppControl, Options, Ui, Window};
use cpui_desktop::SingleInstance;
use std::{collections::VecDeque, time::Instant};

/// Style 3 labels each menu-bar value with its kind ("CPU 42%"); the
/// icon-only and icon+value styles keep the bare value.
fn menu_title(kind: u8, value: String, style: u8) -> String {
    if style == 3 {
        format!("{} {value}", crate::menubar::kind_name(kind))
    } else {
        value
    }
}

fn cpu_temp(s: &lull_model::Snapshot) -> Option<f64> {
    let hardware = match &s.detail {
        lull_model::Detail::Overview(o) => &o.hardware,
        lull_model::Detail::Popover(p) => &p.hardware,
        _ => return None,
    };
    hardware.sensors.as_ref().ok()?.cpu_mean_c.ok()
}

pub struct Lull {
    view: dashboard::Dashboard,
    sampler: crate::sampler::Sampler,
    instance: SingleInstance,
    menubar: Option<Menubar>,
    initial_open: Option<bool>,
    initial_popover: bool,
    popover_history: VecDeque<(f64, f64, f64)>,
    last_pageout: Option<(u64, Instant)>,
    applied_settings: Option<(bool, u8, u8)>,
    dashboard_active: bool,
}

impl Lull {
    pub fn new(instance: SingleInstance, open: bool, eco: bool, page: Page, popover: bool) -> Self {
        let mut app = Self {
            view: Default::default(),
            sampler: Default::default(),
            instance,
            menubar: None,
            initial_open: Some(open),
            initial_popover: popover,
            popover_history: VecDeque::new(),
            last_pageout: None,
            applied_settings: None,
            dashboard_active: false,
        };
        app.view.settings = crate::settings::Settings::load();
        app.view.eco = eco;
        app.view.activity.page = page;
        app
    }

    fn effective_page(&self) -> Page {
        let kind = self.menubar.as_ref().and_then(|m| m.visible_kind());
        if kind.is_some_and(|k| k != crate::menubar::KIND_COMPACT) {
            return Page::Popover;
        }
        let settings = &self.view.settings;
        if settings.compact && (!self.dashboard_active || self.view.activity.page == Page::Settings)
        {
            Page::Overview
        } else if settings.needs_text()
            && (!self.dashboard_active || self.view.activity.page == Page::Settings)
        {
            Page::Popover
        } else {
            self.view.activity.page
        }
    }

    /// Apply menu-bar layout and values immediately, not on the next sample.
    /// A settings edit happens during `ui`, while the normal apply path is in
    /// `update`; without this a style change can sit idle for seconds.
    fn sync_menubar(&mut self) {
        let settings = self.view.settings;
        let sig = (settings.compact, settings.mask(), settings.menu_style);
        if self.applied_settings == Some(sig) {
            return;
        }
        let Some(menubar) = &self.menubar else { return };
        menubar.apply_settings(&settings);
        if settings.compact {
            if let Some(Ok(s)) = &self.sampler.current {
                let data = Self::build_overview(s);
                menubar.apply_overview(&data);
            }
        } else if settings.needs_text()
            && let Some(Ok(s)) = &self.sampler.current
        {
            let titles = Self::menu_titles(s, &settings);
            menubar.apply_titles(&titles);
        }
        self.applied_settings = Some(sig);
    }

    /// Short menu-bar values per kind, from whichever snapshot detail is
    /// currently being sampled. Missing data keeps an em dash rather
    /// than inventing a number.
    fn menu_titles(
        s: &lull_model::Snapshot,
        settings: &crate::settings::Settings,
    ) -> Vec<(u8, String)> {
        use crate::activity::bytes;
        use crate::menubar::{KIND_BATTERY, KIND_CPU, KIND_DISK, KIND_MEMORY, KIND_NETWORK};
        use lull_model::Detail;
        let mut out = Vec::new();
        if settings.show_cpu {
            let t = match &s.cpu {
                Ok(c) => format!("{:.0}%", c.total.busy),
                Err(_) => "—".into(),
            };
            out.push((KIND_CPU, menu_title(KIND_CPU, t, settings.menu_style)));
        }
        if settings.show_memory {
            let t = match (&s.memory.total, &s.memory.vm) {
                (Ok(total), Ok(vm)) if *total > 0 => {
                    let app = vm.internal.saturating_sub(vm.purgeable);
                    let used = app + vm.wired + vm.compressed;
                    format!("{:.0}%", used as f64 / *total as f64 * 100.0)
                }
                _ => "—".into(),
            };
            out.push((KIND_MEMORY, menu_title(KIND_MEMORY, t, settings.menu_style)));
        }
        if settings.show_network {
            let t = match &s.network {
                Ok(links) => {
                    let down: f64 = links
                        .iter()
                        .filter(|l| l.interface.up && !l.interface.loopback)
                        .filter_map(|l| l.bytes_per_second.ok())
                        .map(|r| r.down)
                        .sum();
                    format!("{}/s", bytes(down as u64))
                }
                Err(_) => "—".into(),
            };
            out.push((
                KIND_NETWORK,
                menu_title(KIND_NETWORK, t, settings.menu_style),
            ));
        }
        let disk = match &s.detail {
            Detail::Overview(o) => Some(&o.disk.throughput),
            Detail::Popover(p) => Some(&p.disk.throughput),
            _ => None,
        };
        if settings.show_disk {
            let t = match disk {
                Some(Ok(tp)) => format!("{}/s", bytes((tp.read + tp.write) as u64)),
                _ => "—".into(),
            };
            out.push((KIND_DISK, menu_title(KIND_DISK, t, settings.menu_style)));
        }
        let battery = match &s.detail {
            Detail::Overview(o) => Some(&o.hardware.battery),
            Detail::Popover(p) => Some(&p.hardware.battery),
            _ => None,
        };
        if settings.show_battery {
            let t = match battery {
                Some(Ok(b)) => match b.percent {
                    Ok(p) => format!("{p:.0}%"),
                    Err(_) => "—".into(),
                },
                _ => "—".into(),
            };
            out.push((
                KIND_BATTERY,
                menu_title(KIND_BATTERY, t, settings.menu_style),
            ));
        }
        out
    }

    fn build_popover(
        s: &lull_model::Snapshot,
        history: &mut VecDeque<(f64, f64, f64)>,
        last_pageout: &mut Option<(u64, Instant)>,
    ) -> crate::menubar::PanelData {
        use crate::activity::{build_groups, bytes};
        use crate::menubar::{BLUE, GRAY, GREEN, LIGHT, ORANGE, PanelData, TopRow};
        use lull_model::{Detail, Pressure};
        let mut d = PanelData {
            pressure_text: "—".into(),
            swap_text: "—".into(),
            pageout_text: "—".into(),
            ..Default::default()
        };
        if let Ok(vm) = &s.memory.vm {
            // Activity Monitor classification (not raw queue totals): App
            // memory is anonymous pages minus purgeable; Cached Files are
            // file-backed pages plus purgeable. Using active+inactive as
            // "App" inflated it by the file cache (~2.5 GiB here).
            let app = vm.internal.saturating_sub(vm.purgeable);
            let wired = vm.wired;
            let comp = vm.compressed;
            let cached = vm.external + vm.purgeable;
            let used = app + wired + comp;
            let total_now = s.memory.total.as_ref().copied().unwrap_or(0);
            let available = total_now.saturating_sub(used);
            let free_seg = available.saturating_sub(cached);
            d.segments = vec![
                (bytes(app), app, GREEN),
                (bytes(wired), wired, ORANGE),
                (bytes(comp), comp, BLUE),
                (bytes(cached), cached, GRAY),
                // Legend shows 可用 (cached + free remainder, as in Pulse);
                // the bar segment is only the remainder so widths sum to total.
                (bytes(available), free_seg, LIGHT),
            ];
            let gib = 1024.0f64.powi(3);
            d.used_text = if used as f64 >= gib {
                format!("{:.1} GB", used as f64 / gib)
            } else {
                bytes(used)
            };
            let total = s.memory.total.as_ref().copied().unwrap_or(used + vm.free);
            d.total_text = if total as f64 >= gib {
                format!("{:.1} GB", total as f64 / gib)
            } else {
                bytes(total)
            };
            history.push_back((app as f64, wired as f64, comp as f64));
            while history.len() > 56 {
                history.pop_front();
            }
            d.history = history.iter().copied().collect();
            let now = Instant::now();
            if let Some((prev, t)) = *last_pageout
                && vm.pageout_pages >= prev
                && now > t
            {
                let rate = (vm.pageout_pages - prev) as f64 / now.duration_since(t).as_secs_f64();
                d.pageout_text = format!("{rate:.0}/s");
            }
            *last_pageout = Some((vm.pageout_pages, now));
        }
        if let Ok(sw) = &s.memory.swap {
            d.swap_text = bytes(sw.used);
        }
        match &s.memory.pressure {
            Ok(Pressure::Normal) => {
                d.badge = "✓ 正常".into();
                d.badge_ok = true;
                d.pressure_text = "正常".into();
            }
            Ok(Pressure::Warning) => {
                d.badge = "! 警告".into();
                d.pressure_text = "警告".into();
            }
            Ok(Pressure::Critical) => {
                d.badge = "严重".into();
                d.pressure_text = "严重".into();
            }
            Err(_) => {
                d.badge = "—".into();
            }
        }
        if let Detail::Popover(p) = &s.detail
            && let Ok(scan) = &p.processes
        {
            let mut groups = build_groups(scan, "");
            groups.sort_by_key(|g| std::cmp::Reverse(g.footprint));
            d.top = groups
                .iter()
                .take(5)
                .map(|g| {
                    let rep = &scan.rows[g.root];
                    TopRow {
                        name: rep.name.clone(),
                        size_text: bytes(g.footprint),
                        icon: crate::icons::icon_for(&rep.exe_path)
                            .and_then(|b| crate::icons::ns_image(&b)),
                    }
                })
                .collect();
        }
        d
    }

    fn build_overview(s: &lull_model::Snapshot) -> crate::menubar::OverviewData {
        use crate::activity::bytes;
        use crate::menubar::{OverviewData, OverviewRow};
        use lull_model::{Detail, Pressure};

        let (cpu_level, cpu_value, cpu_detail) = match &s.cpu {
            Ok(c) => (
                c.total.busy / 100.0,
                format!("{:.1}%", c.total.busy),
                format!(
                    "用户 {:.1}% · 系统 {:.1}% · {} 核",
                    c.total.user + c.total.nice,
                    c.total.system,
                    c.cores.len()
                ),
            ),
            _ => (0.0, "—".into(), "读取中".into()),
        };
        let (memory_level, memory_value, memory_detail) = match (&s.memory.total, &s.memory.vm) {
            (Ok(total), Ok(vm)) if *total > 0 => {
                let app = vm.internal.saturating_sub(vm.purgeable);
                let used = app + vm.wired + vm.compressed;
                let level = used as f64 / *total as f64;
                let pressure = match &s.memory.pressure {
                    Ok(Pressure::Normal) => "正常",
                    Ok(Pressure::Warning) => "警告",
                    Ok(Pressure::Critical) => "严重",
                    Err(_) => "—",
                };
                (
                    level,
                    format!("{:.0}%", level * 100.0),
                    format!("{} / {} · 压力 {}", bytes(used), bytes(*total), pressure),
                )
            }
            _ => (0.0, "—".into(), "不可用".into()),
        };
        let (network_value, network_detail, network_level) = match &s.network {
            Ok(links) => {
                let (mut down, mut up) = (0.0f64, 0.0f64);
                let mut main = "—".to_string();
                let mut best = -1.0f64;
                for t in links.iter().filter(|t| !t.interface.loopback) {
                    if let Ok(r) = &t.bytes_per_second {
                        down += r.down;
                        up += r.up;
                        if r.down > best {
                            best = r.down;
                            main = t.interface.name.clone();
                        }
                    }
                }
                let bps = down + up;
                let level = if bps > 0.0 {
                    (bps.max(1.0).log10() / 7.0).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (
                    format!("↓{}/s", bytes(down as u64)),
                    format!("↑{}/s · {}", bytes(up as u64), main),
                    level,
                )
            }
            Err(_) => ("—".into(), "不可用".into(), 0.0),
        };
        let disk = match &s.detail {
            Detail::Overview(o) => Some(&o.disk),
            Detail::Popover(p) => Some(&p.disk),
            _ => None,
        };
        let (disk_value, disk_detail) = match disk.and_then(|d| d.capacity.as_ref().ok()) {
            Some(cap) => (
                bytes(cap.used),
                format!(
                    "共 {} · 可用 {} · {}",
                    bytes(cap.total),
                    bytes(cap.available),
                    cap.filesystem
                ),
            ),
            None => ("—".into(), "不可用".into()),
        };
        let battery = match &s.detail {
            Detail::Overview(o) => Some(&o.hardware.battery),
            Detail::Popover(p) => Some(&p.hardware.battery),
            _ => None,
        };
        let (battery_value, battery_detail, battery_level, powered) = match battery {
            Some(Ok(b)) => {
                let value = b
                    .percent
                    .map_or_else(|_| "—".into(), |v| format!("{v:.0}%"));
                let percent = b
                    .percent
                    .ok()
                    .map(|v| (v / 100.0).clamp(0.0, 1.0))
                    .unwrap_or(1.0);
                let powered = b.external.unwrap_or(false) || b.charging.unwrap_or(false);
                let mut detail = if b.external.unwrap_or(false) {
                    "外接电源".to_string()
                } else {
                    "电池供电".to_string()
                };
                if b.charging.unwrap_or(false) {
                    detail.push_str(" · 充电中");
                }
                if let Ok(m) = b.remaining_minutes
                    && m > 0
                {
                    if m >= 60 {
                        detail.push_str(&format!(" · {} h {} min", m / 60, m % 60));
                    } else {
                        detail.push_str(&format!(" · {m} 分钟"));
                    }
                }
                (value, detail, if powered { 1.0 } else { percent }, powered)
            }
            _ => ("—".into(), "不可用".into(), 1.0, false),
        };
        let tooltip = format!("CPU {cpu_value} · 内存 {memory_value} · 网络 {network_value}");
        OverviewData {
            rows: vec![
                OverviewRow {
                    title: "CPU".into(),
                    value: cpu_value,
                    detail: cpu_detail,
                },
                OverviewRow {
                    title: "内存".into(),
                    value: memory_value,
                    detail: memory_detail,
                },
                OverviewRow {
                    title: "网络".into(),
                    value: network_value,
                    detail: network_detail,
                },
                OverviewRow {
                    title: "磁盘".into(),
                    value: disk_value,
                    detail: disk_detail,
                },
                OverviewRow {
                    title: "电池".into(),
                    value: battery_value,
                    detail: battery_detail,
                },
            ],
            cpu: cpu_level,
            memory: memory_level,
            battery: battery_level,
            network: network_level,
            powered,
            tooltip,
        }
    }

    fn build_generic(kind: u8, s: &lull_model::Snapshot) -> crate::menubar::GenericData {
        use crate::activity::bytes;
        use crate::menubar::{GenericData, KIND_BATTERY, KIND_CPU, KIND_DISK, KIND_NETWORK};
        use lull_model::Detail;
        // Cpu::Load fields are already percentages in 0–100, not shares.
        let pct = |v: f64| format!("{v:.1}%");
        match kind {
            KIND_CPU => {
                let mut d = GenericData {
                    title: "CPU".into(),
                    big: "—".into(),
                    subtitle: "当前总使用率".into(),
                    rows: vec![("状态".into(), "读取中".into())],
                    cores: Vec::new(),
                };
                if let Ok(c) = &s.cpu {
                    d.big = pct(c.total.busy);
                    let cores: Vec<f64> = c
                        .cores
                        .iter()
                        .filter_map(|r| r.as_ref().ok())
                        .map(|l| l.busy)
                        .collect();
                    let temp = cpu_temp(s).map_or_else(|| "—".into(), |v| format!("{v:.0} °C"));
                    d.rows = vec![
                        ("用户".into(), pct(c.total.user + c.total.nice)),
                        ("系统".into(), pct(c.total.system)),
                        ("空闲".into(), pct(c.total.idle)),
                        ("温度".into(), temp),
                    ];
                    d.cores = cores;
                }
                d
            }
            KIND_NETWORK => {
                let mut d = GenericData {
                    title: "网络".into(),
                    big: "—".into(),
                    subtitle: "下行速度".into(),
                    rows: vec![("状态".into(), "不可用".into())],
                    cores: Vec::new(),
                };
                if let Ok(links) = &s.network {
                    let (mut down, mut up, mut rx, mut tx) = (0.0f64, 0.0f64, 0u64, 0u64);
                    let mut main = "—".to_string();
                    let mut best = -1.0f64;
                    for t in links.iter().filter(|t| !t.interface.loopback) {
                        rx += t.interface.counters.rx_bytes;
                        tx += t.interface.counters.tx_bytes;
                        if let Ok(r) = &t.bytes_per_second {
                            down += r.down;
                            up += r.up;
                            if r.down > best {
                                best = r.down;
                                main = t.interface.name.clone();
                            }
                        }
                    }
                    d.big = format!("{}/s", bytes(down as u64));
                    d.rows = vec![
                        ("下载".into(), format!("{}/s", bytes(down as u64))),
                        ("上传".into(), format!("{}/s", bytes(up as u64))),
                        ("已接收".into(), bytes(rx)),
                        ("已发送".into(), bytes(tx)),
                        ("接口".into(), format!("{} 个", links.len())),
                        ("主接口".into(), main),
                    ];
                }
                d
            }
            KIND_DISK => {
                let mut d = GenericData {
                    title: "磁盘".into(),
                    big: "—".into(),
                    subtitle: "容量".into(),
                    rows: vec![("状态".into(), "读取中".into())],
                    cores: Vec::new(),
                };
                if let Detail::Popover(p) = &s.detail {
                    if let Ok(cap) = &p.disk.capacity {
                        d.big = bytes(cap.used);
                        d.subtitle = format!("共 {}", bytes(cap.total));
                        d.rows = vec![
                            ("可用".into(), bytes(cap.available)),
                            ("文件系统".into(), cap.filesystem.clone()),
                        ];
                    }
                    if let Ok(th) = &p.disk.throughput {
                        d.rows
                            .push(("读取".into(), format!("{}/s", bytes(th.read as u64))));
                        d.rows
                            .push(("写入".into(), format!("{}/s", bytes(th.write as u64))));
                    }
                }
                d
            }
            KIND_BATTERY => {
                let mut d = GenericData {
                    title: "电池".into(),
                    big: "—".into(),
                    subtitle: "电池状态".into(),
                    rows: vec![("状态".into(), "不可用".into())],
                    cores: Vec::new(),
                };
                if let Detail::Popover(p) = &s.detail
                    && let Ok(b) = &p.hardware.battery
                {
                    d.big = b
                        .percent
                        .map_or_else(|_| "—".into(), |v| format!("{v:.0}%"));
                    let mut state = if b.external.unwrap_or(false) {
                        "外接电源".to_string()
                    } else {
                        "电池供电".to_string()
                    };
                    if b.charging.unwrap_or(false) {
                        state.push_str(" · 充电中");
                    }
                    let remain = b.remaining_minutes.map_or_else(
                        |_| "—".to_string(),
                        |m| {
                            if m >= 60 {
                                format!("{} h {} min", m / 60, m % 60)
                            } else {
                                format!("{m} 分钟")
                            }
                        },
                    );
                    d.rows = vec![
                        ("状态".into(), state),
                        (
                            "功率".into(),
                            b.watts_abs
                                .map_or_else(|_| "—".into(), |v| format!("{v:.1} W")),
                        ),
                        ("预计剩余".into(), remain),
                        (
                            "健康度".into(),
                            b.health_percent
                                .map_or_else(|_| "—".into(), |v| format!("{v:.0}%")),
                        ),
                    ];
                }
                d
            }
            _ => GenericData::default(),
        }
    }
}

impl App for Lull {
    fn update(&mut self, app: &mut AppControl<'_>) {
        let mut open = false;
        if let Some(requested) = self.initial_open.take() {
            self.instance.wake_with(app.waker());
            let menubar = Menubar::new(app.waker());
            menubar.apply_settings(&self.view.settings);
            self.applied_settings = Some((
                self.view.settings.compact,
                self.view.settings.mask(),
                self.view.settings.menu_style,
            ));
            self.menubar = Some(menubar);
            open = requested;
        }
        // Handle only known flags. Never execute forwarded paths.
        for activation in self.instance.activations() {
            if matches!(activation.args(), [flag] if flag == "--quit") {
                return app.quit();
            }
            if matches!(activation.args(), [flag] if flag == "--eco") {
                self.view.eco = true;
            }
            match activation.args() {
                [flag] if flag == "--processes" => self.view.activity.page = Page::Processes,
                [flag] if flag == "--history" => self.view.activity.page = Page::History,
                [flag] if flag == "--hardware" => self.view.activity.page = Page::Hardware,
                [flag] if flag == "--disk" => self.view.activity.page = Page::Disk,
                [flag] if flag == "--open" => self.view.activity.page = Page::Overview,
                _ => {}
            }
            if activation.args().iter().any(|a| a == "--popover") {
                if let Some(m) = &self.menubar {
                    m.show();
                }
            } else {
                open = true;
            }
        }
        if let Some(menubar) = &self.menubar {
            for event in menubar.poll() {
                match event {
                    StatusEvent::OpenDashboard => open = true,
                    StatusEvent::Quit => return app.quit(),
                }
            }
        } else if !open && app.windows().is_empty() {
            return app.quit();
        }
        if self.initial_popover {
            match &self.menubar {
                Some(m) if m.shown() => self.initial_popover = false,
                Some(m) => m.show(),
                None => {}
            }
        }
        let popover_visible = self.menubar.as_ref().is_some_and(|m| m.visible());
        self.dashboard_active =
            app.is_window_visible(Window::MAIN) && !app.is_window_minimized(Window::MAIN);
        self.sync_menubar();
        let visible =
            open || popover_visible || self.dashboard_active || self.view.settings.needs_live();
        if self.view.settings.compact && !self.dashboard_active {
            self.sampler
                .slow
                .store(!popover_visible, std::sync::atomic::Ordering::Relaxed);
        }
        self.sampler.set_page(self.effective_page() as u8);
        self.sampler.update(visible, app.waker());
        if !visible {
            self.view.clear();
        } else if let Some(Ok(s)) = &self.sampler.current {
            self.view.accept(s);
            if self.view.settings.compact
                && let Some(m) = &self.menubar
            {
                let d = Self::build_overview(s);
                m.apply_overview(&d);
            }
            if popover_visible && let Some(m) = &self.menubar {
                match m.visible_kind() {
                    Some(crate::menubar::KIND_MEMORY) => {
                        let d = Self::build_popover(
                            s,
                            &mut self.popover_history,
                            &mut self.last_pageout,
                        );
                        m.apply(&d);
                    }
                    Some(crate::menubar::KIND_COMPACT) | None => {}
                    Some(k) => {
                        let d = Self::build_generic(k, s);
                        m.apply_generic(k, &d);
                    }
                }
            }
            if !self.view.settings.compact
                && self.view.settings.needs_text()
                && let Some(m) = &self.menubar
            {
                let titles = Self::menu_titles(s, &self.view.settings);
                m.apply_titles(&titles);
            }
        }
        if let Some(m) = &self.menubar {
            m.set_dock_visible(app.is_window_visible(Window::MAIN));
        }
        if open {
            app.open_window(
                Window::MAIN,
                Options::new("Lull · Dashboard")
                    .size(920, 720)
                    .min_size(800, 720),
            );
            // An accessory (menu-bar) app isn't activated by showing a
            // window; focus also brings the app forward so the panel
            // isn't opened behind the frontmost app.
            app.focus_window(Window::MAIN);
        }
        if app.windows().contains(&Window::MAIN) && !app.is_window_visible(Window::MAIN) {
            app.hide_window(Window::MAIN);
        }
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        let popover = self.menubar.as_ref().is_some_and(|m| m.visible());
        self.view
            .draw(ui, self.menubar.is_some(), self.sampler.current.as_ref());
        self.sync_menubar();
        self.sampler.set_page(self.effective_page() as u8);
        self.sampler.slow.store(
            self.view.eco || (!ui.window_focused() && !popover),
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lull_model::{Cpu, Detail, Issue, Load, Memory, Snapshot, Stamp};
    use std::time::Duration;

    fn load(busy: f64, user: f64, system: f64, idle: f64) -> Load {
        Load {
            busy,
            user,
            system,
            idle,
            nice: 0.0,
        }
    }

    fn snapshot(cpu: Cpu) -> Snapshot {
        Snapshot {
            detail: Detail::None,
            stamp: Stamp {
                continuous: Duration::ZERO,
                awake: Duration::ZERO,
            },
            cpu: Ok(cpu),
            memory: Memory {
                pressure: Err(Issue::Unsupported),
                total: Err(Issue::Unsupported),
                vm: Err(Issue::Unsupported),
                swap: Err(Issue::Unsupported),
            },
            network: Err(Issue::Unsupported),
        }
    }

    #[test]
    fn cpu_panel_uses_precomputed_percentages() {
        let cpu = Cpu {
            total: load(42.0, 20.0, 22.0, 58.0),
            cores: vec![
                Ok(load(75.0, 75.0, 0.0, 25.0)),
                Ok(load(25.0, 0.0, 25.0, 75.0)),
            ],
            interval: Duration::from_secs(1),
        };
        let d = Lull::build_generic(crate::menubar::KIND_CPU, &snapshot(cpu));
        assert_eq!(d.big, "42.0%");
        assert_eq!(d.rows[0], ("用户".into(), "20.0%".into()));
        assert_eq!(d.rows[1], ("系统".into(), "22.0%".into()));
        assert_eq!(d.rows[2], ("空闲".into(), "58.0%".into()));
        assert_eq!(d.rows[3], ("温度".into(), "—".into()));
        assert_eq!(d.cores, vec![75.0, 25.0]);
    }

    #[test]
    fn overview_rows_share_the_cpu_percentages() {
        let cpu = Cpu {
            total: load(42.0, 20.0, 22.0, 58.0),
            cores: vec![Ok(load(42.0, 20.0, 22.0, 58.0))],
            interval: Duration::from_secs(1),
        };
        let d = Lull::build_overview(&snapshot(cpu));
        assert_eq!(d.rows.len(), 5);
        assert_eq!(d.rows[0].value, "42.0%");
        assert_eq!(d.rows[1].value, "—");
        assert!((d.cpu - 0.42).abs() < 1e-9);
        assert!(d.tooltip.starts_with("CPU 42.0%"));
    }

    #[test]
    fn label_and_value_style_prefixes_kind() {
        use crate::menubar::KIND_CPU;
        assert_eq!(menu_title(KIND_CPU, "42%".into(), 3), "CPU 42%");
        assert_eq!(menu_title(KIND_CPU, "42%".into(), 1), "42%");
        assert_eq!(menu_title(KIND_CPU, "42%".into(), 2), "42%");
    }
}
