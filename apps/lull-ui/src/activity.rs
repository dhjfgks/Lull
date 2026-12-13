//! Functional access to on-demand diagnostics. No system calls in the view.
use cpui::{Color, IconName, Rect, Scrollbar, Sizing, Sort, SortDirection, Style, TableColumn, Ui};
use lull_model::{Detail, Disk, Issue, Processes, Snapshot};
use std::{cmp::Ordering, time::Duration};

const BLUE: Color = Color::hex(0x4189e5);
const TEAL: Color = Color::hex(0x17aa92);
const GREEN: Color = Color::hex(0x22a06b);
const ORANGE: Color = Color::hex(0xd97706);
const PURPLE: Color = Color::hex(0x8b5cf6);

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Page {
    #[default]
    Overview,
    Processes,
    Disk,
    History,
    Hardware,
    /// Menu-bar popover: samples process detail like Processes, but is
    /// never the dashboard's own page.
    Popover,
    Settings,
}
impl Page {
    pub fn from_id(n: u8) -> Self {
        match n {
            1 => Self::Processes,
            2 => Self::Disk,
            3 => Self::History,
            4 => Self::Hardware,
            5 => Self::Popover,
            6 => Self::Settings,
            _ => Self::Overview,
        }
    }
}

pub struct Activity {
    pub page: Page,
    query: String,
    sort: Option<Sort>,
    /// Selected group root identity (pid, start_ticks): survives re-sorting
    /// and refreshes, unlike a row position.
    pub(crate) selected_key: Option<(i32, u64)>,
    /// A member selected inside the detail panel; `None` shows the group.
    detail_key: Option<(i32, u64)>,
    pending_kill: Option<PendingKill>,
    kill_note: Option<(String, bool)>,
}

#[derive(Clone)]
struct PendingKill {
    pids: Vec<i32>,
    force: bool,
    label: String,
}

impl Default for Activity {
    fn default() -> Self {
        Self {
            page: Page::default(),
            query: String::new(),
            sort: Some(Sort::descending(3)),
            selected_key: None,
            detail_key: None,
            pending_kill: None,
            kill_note: None,
        }
    }
}

impl Activity {
    pub fn draw(&mut self, ui: &mut Ui<'_>, sample: &Snapshot) {
        match (self.page, &sample.detail) {
            (Page::Processes, Detail::Processes(Ok(scan))) => {
                self.processes(ui, scan, sample.stamp.continuous)
            }
            (Page::Processes, Detail::Processes(Err(_))) => {
                ui.text("进程数据暂不可用");
            }
            (Page::Hardware, Detail::Hardware(h)) => hardware(ui, h),
            (Page::Disk, Detail::Disk(disk)) => storage(ui, disk),
            _ => {
                ui.text("正在载入…");
            }
        }
    }

    fn processes(&mut self, ui: &mut Ui<'_>, scan: &Processes, _now: Duration) {
        let mut changed = false;
        ui.row().w_fill().gap(10).children(|ui| {
            changed |= ui
                .text_input(&mut self.query)
                .placeholder("进程名或 PID")
                .w(280)
                .changed();
        });
        let groups = build_groups(scan, &self.query);
        let shown_groups = groups.len();
        let sort = self.sort.unwrap_or_else(|| Sort::descending(3));
        let descending = sort.direction == SortDirection::Descending;
        let mut groups = groups;
        groups.sort_by(|a, b| {
            let ord = compare_group(scan, a, b, sort.column);
            if descending { ord.reverse() } else { ord }
        });
        let mut sel_pos: Option<usize> = self.selected_key.and_then(|(pid, start)| {
            groups.iter().position(|g| {
                let r = &scan.rows[g.root];
                r.pid == pid && r.start_ticks == start
            })
        });
        let before = sel_pos;
        ui.text(format_args!(
            "{} 个进程 · {} 个分组 · 受权限限制 {} · 已退出 {}{}",
            scan.rows.len(),
            shown_groups,
            scan.denied,
            scan.gone,
            if scan.failed > 0 {
                format!(" · {} 个读取失败", scan.failed)
            } else {
                String::new()
            }
        ))
        .muted();
        if scan.first_error.is_some() {
            ui.text("部分进程数据暂不可用").text_sm().muted();
        }
        // The table keeps every column even when the detail docks on the
        // right; it scrolls horizontally instead of hiding read/write data.
        let columns: Vec<TableColumn> = vec![
            TableColumn::new("名称").w(220).resizable().sortable(),
            TableColumn::new("PID").w(64),
            TableColumn::new("%CPU").w(68).sortable(),
            TableColumn::new("内存").w(100).sortable(),
            TableColumn::new("线程").w(56).sortable(),
            TableColumn::new("读取/s").w(92).sortable(),
            TableColumn::new("写入/s").w(92).sortable(),
        ];
        ui.row().w_fill().h(Sizing::FILL).gap(12).children(|ui| {
            ui.column().w_fill().h(Sizing::FILL).children(|ui| {
                let resp = ui
                    .table(&columns, groups.len())
                    .sort(&mut self.sort)
                    .selected(&mut sel_pos)
                    .h(Sizing::FILL)
                    .row_height(28)
                    .scrollbar(Scrollbar::Auto)
                    .scrollbar_gutter()
                    .show(|row, i| {
                        let g = &groups[i];
                        let rep = &scan.rows[g.root];
                        let icon = crate::icons::icon_for(&rep.exe_path);
                        row.cell(|ui| {
                            ui.row().w_fill().gap(8).children(|ui| {
                                match &icon {
                                    Some(bitmap) => {
                                        ui.image(bitmap).w(16).h(16);
                                    }
                                    None => {
                                        let icon = fallback_icon(&rep.exe_path, &rep.name);
                                        let color = icon_color(icon, ui.theme().muted_foreground);
                                        ui.icon(icon).size(16).text_color(color);
                                    }
                                }
                                ui.text(&rep.name).truncate().tooltip(rep.name.as_str());
                            });
                        });
                        row.text(rep.pid);
                        match g.cpu {
                            Some(n) => {
                                row.text(format_args!("{n:.1}%"));
                            }
                            None => {
                                row.text("—");
                            }
                        }
                        row.text(bytes(g.footprint));
                        row.text(g.threads);
                        match (g.read, g.write) {
                            (Some(r), Some(w)) => {
                                row.text(format_args!("{:.1} KiB/s", r / 1024.));
                                row.text(format_args!("{:.1} KiB/s", w / 1024.));
                            }
                            _ => {
                                row.text("—");
                                row.text("—");
                            }
                        }
                    });
                let clicked = resp.response().clicked();
                if sel_pos != before {
                    self.selected_key = sel_pos.map(|i| {
                        let r = &scan.rows[groups[i].root];
                        (r.pid, r.start_ticks)
                    });
                    self.detail_key = None;
                    self.pending_kill = None;
                    self.kill_note = None;
                } else if before.is_some() && clicked {
                    // A single click on the selected row closes the detail panel.
                    self.selected_key = None;
                    sel_pos = None;
                    self.detail_key = None;
                    self.pending_kill = None;
                    self.kill_note = None;
                }
            });
            if let Some(idx) = self.selected_key.and_then(|(pid, start)| {
                groups.iter().position(|g| {
                    let r = &scan.rows[g.root];
                    pid == r.pid && start == r.start_ticks
                })
            }) {
                self.process_detail(ui, scan, &groups, idx);
            }
        });
        let _ = changed;
    }

    fn process_detail(&mut self, ui: &mut Ui<'_>, scan: &Processes, groups: &[Group], idx: usize) {
        let g = &groups[idx];
        let root = &scan.rows[g.root];
        let member_idx = self.detail_key.and_then(|(pid, start)| {
            g.members.iter().copied().find(|&i| {
                let p = &scan.rows[i];
                p.pid == pid && p.start_ticks == start
            })
        });
        let individual = member_idx.is_some();
        let selected_idx = member_idx.unwrap_or(g.root);
        let p = &scan.rows[selected_idx];
        let (footprint, resident, threads, cpu, read, write) = if individual {
            (
                p.footprint,
                p.resident_bytes,
                p.threads,
                p.cpu_percent.ok(),
                p.throughput.ok().map(|r| r.read),
                p.throughput.ok().map(|r| r.write),
            )
        } else {
            (g.footprint, g.resident, g.threads, g.cpu, g.read, g.write)
        };
        let grouped = !individual && g.members.len() > 1;
        let cpu_text = cpu.map_or_else(|| "—".to_string(), |n| format!("{n:.1}%"));
        let (read, write) = match (read, write) {
            (Some(r), Some(w)) => (
                format!("{:.1} KiB/s", r / 1024.),
                format!("{:.1} KiB/s", w / 1024.),
            ),
            _ => ("—".into(), "—".into()),
        };
        let memory_fraction = if footprint > 0 {
            Some(resident as f64 / footprint as f64)
        } else {
            None
        };
        let ppid = if p.ppid > 0 {
            p.ppid.to_string()
        } else {
            "—".to_string()
        };
        let subtitle = format!(
            "PID {} · PPID {}{}",
            p.pid,
            ppid,
            if grouped {
                format!(" · {} 个进程聚合", g.members.len())
            } else if g.members.len() > 1 {
                " · 组内进程".to_string()
            } else {
                String::new()
            }
        );
        let targets: Vec<i32> = if individual {
            vec![p.pid]
        } else {
            g.members.iter().map(|&i| scan.rows[i].pid).collect()
        };
        let target_label = if individual {
            format!("{} (PID {})", p.name, p.pid)
        } else {
            format!("{} 组 · {} 个进程", root.name, targets.len())
        };
        let runtime = runtime_text(p.start_unix_us);
        let state = state_name(p.state);
        let mut members: Vec<usize> = g.members.clone();
        members.sort_by_key(|&i| std::cmp::Reverse(scan.rows[i].footprint));
        let mut member_sel = self.detail_key.and_then(|(pid, start)| {
            members.iter().position(|&i| {
                let m = &scan.rows[i];
                m.pid == pid && m.start_ticks == start
            })
        });
        let before_member = member_sel;
        ui.card().w(300).h_fill().children(|ui| {
            ui.scroll()
                .w_fill()
                .h_fill()
                .scrollbar(Scrollbar::Auto)
                .children(|ui| {
                    ui.column().w_fill().gap(7).children(|ui| {
                        ui.row().w_fill().gap(9).items_center().children(|ui| {
                            process_icon(ui, &p.exe_path, &p.name, 32.0);
                            ui.column().w_fill().gap(1).children(|ui| {
                                ui.text(&p.name)
                                    .font_bold()
                                    .truncate()
                                    .tooltip(p.name.as_str());
                                ui.text(&subtitle)
                                    .text_sm()
                                    .muted()
                                    .truncate()
                                    .tooltip(subtitle.as_str());
                            });
                            if ui
                                .button("收起")
                                .icon(IconName::Close)
                                .icon_only()
                                .small()
                                .ghost()
                                .tooltip("收起详情")
                                .clicked()
                            {
                                self.selected_key = None;
                                self.detail_key = None;
                                self.pending_kill = None;
                            }
                        });
                        ui.row().w_fill().gap(6).children(|ui| {
                            if ui
                                .button("退出")
                                .small()
                                .outline()
                                .icon(IconName::Power)
                                .clicked()
                            {
                                self.pending_kill = Some(PendingKill {
                                    pids: targets.clone(),
                                    force: false,
                                    label: target_label.clone(),
                                });
                            }
                            if ui
                                .button("强制退出")
                                .small()
                                .danger()
                                .icon(IconName::Power)
                                .clicked()
                            {
                                self.pending_kill = Some(PendingKill {
                                    pids: targets.clone(),
                                    force: true,
                                    label: target_label.clone(),
                                });
                            }
                            ui.spacer();
                            if individual
                                && ui
                                    .button("返回组")
                                    .small()
                                    .ghost()
                                    .icon(IconName::ChevronLeft)
                                    .clicked()
                            {
                                self.detail_key = None;
                            }
                        });
                        if let Some(pending) = self.pending_kill.clone() {
                            let danger = ui.theme().danger;
                            ui.container(
                                Style::column()
                                    .w_fill()
                                    .gap(4)
                                    .p(8)
                                    .bg(danger.alpha(0.08))
                                    .rounded(8.0),
                            )
                            .children(|ui| {
                                ui.text(format!(
                                    "确认{}？",
                                    if pending.force {
                                        "强制退出"
                                    } else {
                                        "退出"
                                    }
                                ))
                                .text_sm()
                                .font_bold()
                                .text_color(danger);
                                ui.text(format!(
                                    "{} · 共 {} 个进程",
                                    pending.label,
                                    pending.pids.len()
                                ))
                                .text_sm()
                                .muted()
                                .truncate();
                                ui.row().gap(6).children(|ui| {
                                    if ui.button("取消").small().ghost().clicked() {
                                        self.pending_kill = None;
                                    }
                                    if ui.button("确认").small().danger().clicked() {
                                        let (ok, failed) =
                                            signal_pids(&pending.pids, pending.force);
                                        self.kill_note = Some((
                                            format!(
                                                "已发送{}：{} 成功，{} 失败",
                                                if pending.force {
                                                    "强制退出信号"
                                                } else {
                                                    "退出信号"
                                                },
                                                ok,
                                                failed
                                            ),
                                            failed > 0,
                                        ));
                                        self.pending_kill = None;
                                    }
                                });
                            });
                        }
                        if let Some((note, failed)) = &self.kill_note {
                            let color = if *failed {
                                ui.theme().danger
                            } else {
                                ui.theme().success
                            };
                            ui.text(note).text_sm().text_color(color);
                        }
                        ui.row().w_fill().gap(8).children(|ui| {
                            visual_tile(
                                ui,
                                IconName::Cpu,
                                "CPU",
                                cpu_text,
                                cpu.map(|n| n / 100.),
                                BLUE,
                                "单核 100%",
                            );
                            visual_tile(
                                ui,
                                IconName::Layers,
                                "内存",
                                bytes(footprint),
                                memory_fraction,
                                GREEN,
                                &format!("常驻 {}", bytes(resident)),
                            );
                        });
                        ui.row().w_fill().gap(6).children(|ui| {
                            mini_tile(ui, "线程", threads.to_string());
                            mini_tile(ui, "读取", read);
                            mini_tile(ui, "写入", write);
                        });
                        ui.separator();
                        ui.text("详细信息").text_sm().font_bold();
                        ui.column().w_fill().gap(4).children(|ui| {
                            detail_row(ui, "运行时长", runtime);
                            detail_row(ui, "状态", state);
                            detail_row(ui, "CPU 时间", cpu_time(p.cpu_ns));
                            detail_row(ui, "驻留内存", bytes(resident));
                            detail_row(ui, "虚拟内存", bytes(p.virtual_bytes));
                            detail_row(ui, "累计读取", bytes(p.io.read));
                            detail_row(ui, "累计写入", bytes(p.io.written));
                            ui.row().w_fill().items_center().gap(6).children(|ui| {
                                ui.text("父进程").text_sm().muted();
                                ui.spacer();
                                match scan
                                    .rows
                                    .iter()
                                    .find(|r| p.ppid > 0 && r.pid == p.ppid && r.pid != p.pid)
                                {
                                    Some(par) => {
                                        process_icon(ui, &par.exe_path, &par.name, 14.0);
                                        ui.text(&par.name)
                                            .text_sm()
                                            .truncate()
                                            .tooltip(par.name.as_str());
                                        ui.text(format!("PID {}", par.pid)).text_sm().muted();
                                    }
                                    None => {
                                        ui.text("—").text_sm();
                                    }
                                }
                            });
                        });
                        ui.row().w_fill().items_center().children(|ui| {
                            ui.text("命令").text_sm().muted();
                            ui.spacer();
                            if ui
                                .button("复制")
                                .icon(IconName::Copy)
                                .icon_only()
                                .small()
                                .ghost()
                                .tooltip("复制命令路径")
                                .clicked()
                            {
                                ui.copy_text(&p.exe_path);
                                ui.toast("命令路径已复制").success();
                            }
                        });
                        ui.container(
                            Style::column()
                                .w_fill()
                                .p(7)
                                .bg(ui.theme().muted)
                                .rounded(6.0),
                        )
                        .children(|ui| {
                            ui.text(&p.exe_path)
                                .text_sm()
                                .muted()
                                .truncate()
                                .tooltip(p.exe_path.as_str());
                        });
                        if g.members.len() > 1 {
                            ui.separator();
                            ui.text(format!("进程构成 · {} 个", members.len()))
                                .text_sm()
                                .font_bold();
                            let columns = [
                                TableColumn::new("名称").w_fill(),
                                TableColumn::new("PID").w(52),
                                TableColumn::new("PPID").w(52),
                                TableColumn::new("内存").w(70),
                            ];
                            let table = ui
                                .table(&columns, members.len())
                                .selected(&mut member_sel)
                                .h(150)
                                .row_height(22)
                                .scrollbar(Scrollbar::Auto)
                                .show(|row, i| {
                                    let m = &scan.rows[members[i]];
                                    row.cell(|ui| {
                                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                                            process_icon(ui, &m.exe_path, &m.name, 14.0);
                                            ui.text(&m.name)
                                                .text_sm()
                                                .truncate()
                                                .tooltip(m.name.as_str());
                                        });
                                    });
                                    row.text(m.pid);
                                    row.text(m.ppid);
                                    row.text(bytes(m.footprint));
                                });
                            let clicked = table.response().clicked();
                            if member_sel != before_member {
                                self.detail_key = member_sel.map(|i| {
                                    let m = &scan.rows[members[i]];
                                    (m.pid, m.start_ticks)
                                });
                            } else if before_member.is_some() && clicked {
                                self.detail_key = None;
                            }
                        }
                        ui.text("单击该行或关闭按钮收起详情").text_sm().muted();
                    });
                });
        });
    }
}

fn signal_pids(pids: &[i32], force: bool) -> (usize, usize) {
    let own = std::process::id() as i32;
    let (mut ok, mut failed) = (0, 0);
    for &pid in pids {
        if pid <= 1 || pid == own || lull_macos::signal(pid, force).is_err() {
            failed += 1;
        } else {
            ok += 1;
        }
    }
    (ok, failed)
}

fn process_icon(ui: &mut Ui<'_>, exe_path: &str, name: &str, size: f32) {
    if let Some(bitmap) = crate::icons::icon_for(exe_path) {
        ui.image(&bitmap).w(size).h(size);
        return;
    }
    let theme = ui.theme();
    let icon = fallback_icon(exe_path, name);
    let color = icon_color(icon, theme.muted_foreground);
    ui.container(
        Style::row()
            .w(size)
            .h(size)
            .bg(theme.muted)
            .rounded(size * 0.25)
            .items_center()
            .justify_center(),
    )
    .children(|ui| {
        ui.icon(icon).size(size * 0.72).text_color(color);
    });
}

fn visual_tile(
    ui: &mut Ui<'_>,
    icon: IconName,
    label: &str,
    value: impl std::fmt::Display,
    fraction: Option<f64>,
    color: Color,
    note: &str,
) {
    ui.container(
        Style::column()
            .w_fill()
            .gap(4)
            .p(9)
            .bg(color.alpha(0.08))
            .rounded(8.0),
    )
    .children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            ui.row().gap(5).items_center().children(|ui| {
                ui.icon(icon).size(13).text_color(color);
                ui.text(label).text_sm().muted();
            });
            ui.spacer();
            ui.text(value).font_bold();
        });
        if let Some(fraction) = fraction {
            dot_grid(ui, fraction, color);
        }
        ui.text(note).text_sm().muted().truncate();
    });
}

fn dot_grid(ui: &mut Ui<'_>, fraction: f64, color: Color) {
    const COLS: usize = 30;
    const ROWS: usize = 4;
    let total = COLS * ROWS;
    let active = ((fraction.clamp(0., 1.) * total as f64).round() as usize).min(total);
    let first = total - active;
    ui.canvas(Sizing::FILL, 26).paint(|p| {
        let (w, h) = p.size();
        let cell_w = w / COLS as f32;
        let cell_h = h / ROWS as f32;
        let size = (cell_w.min(cell_h) * 0.55).max(2.);
        for i in 0..total {
            let col = i % COLS;
            let row = i / COLS;
            let x = col as f32 * cell_w + (cell_w - size) / 2.;
            let y = row as f32 * cell_h + (cell_h - size) / 2.;
            let color = if i >= first { color } else { color.alpha(0.16) };
            p.rounded(Rect::new(x, y, size, size), size / 2., color);
        }
    });
}

fn runtime_text(start_unix_us: u64) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return "—".to_string();
    };
    let now = now.as_secs();
    let started = start_unix_us / 1_000_000;
    if started == 0 || started > now {
        return "—".to_string();
    }
    let seconds = now - started;
    let days = seconds / 86_400;
    let hours = (seconds % 86_400) / 3_600;
    let minutes = (seconds % 3_600) / 60;
    if days > 0 {
        format!("{days} 天 {hours} 小时")
    } else if hours > 0 {
        format!("{hours} 小时 {minutes} 分")
    } else {
        format!("{minutes} 分")
    }
}

fn state_name(state: u32) -> &'static str {
    match state {
        1 => "空闲",
        2 => "运行",
        3 => "睡眠",
        4 => "停止",
        5 => "僵尸",
        _ => "未知",
    }
}

fn mini_tile(ui: &mut Ui<'_>, label: &str, value: impl std::fmt::Display) {
    ui.column()
        .w_fill()
        .gap(1)
        .p(7)
        .bg_muted()
        .rounded_sm()
        .children(|ui| {
            ui.text(label).text_sm().muted();
            ui.text(value).text_sm().font_bold().truncate();
        });
}

fn detail_row(ui: &mut Ui<'_>, label: &str, value: impl std::fmt::Display) {
    ui.row().w_fill().items_center().children(|ui| {
        ui.text(label).text_sm().muted();
        ui.spacer();
        ui.text(value).text_sm().truncate();
    });
}

fn icon_color(icon: IconName, fallback: Color) -> Color {
    match icon {
        IconName::Terminal => GREEN,
        IconName::Server => BLUE,
        IconName::Globe => TEAL,
        IconName::Cpu => PURPLE,
        IconName::Gear => ORANGE,
        IconName::Monitor => BLUE,
        IconName::Wifi => TEAL,
        IconName::User => PURPLE,
        _ => fallback,
    }
}

fn fallback_icon(exe_path: &str, name: &str) -> IconName {
    let name = name.to_ascii_lowercase();
    let path = exe_path.to_ascii_lowercase();
    let shell = matches!(
        name.as_str(),
        "zsh" | "bash" | "fish" | "sh" | "dash" | "tcsh" | "csh" | "login"
    ) || path.starts_with("/bin/") && name.contains("sh");
    if shell {
        return IconName::Terminal;
    }
    if name.contains("webkit") || name.contains("helper") || name.contains("renderer") {
        return IconName::Globe;
    }
    if name == "kernel_task" {
        return IconName::Cpu;
    }
    if name == "launchd" {
        return IconName::Gear;
    }
    if name == "windowserver" {
        return IconName::Monitor;
    }
    if name == "loginwindow" {
        return IconName::User;
    }
    if name.contains("network") || name.contains("wifi") || name.contains("commcenter") {
        return IconName::Wifi;
    }
    if name.starts_with("com.apple.") || path.starts_with("/system/library/") {
        return IconName::Server;
    }
    IconName::File
}

/// Processes collapsed under their topmost ancestor present in the scan,
/// so helpers (renderers, GPU processes) aggregate into their app.
/// Aggregation is over the members' own reported values only.
pub struct Group {
    pub(crate) root: usize,
    pub(crate) members: Vec<usize>,
    pub(crate) footprint: u64,
    resident: u64,
    threads: u32,
    cpu: Option<f64>,
    read: Option<f64>,
    write: Option<f64>,
}

pub(crate) fn build_groups(scan: &Processes, query: &str) -> Vec<Group> {
    use std::collections::HashMap;
    let by_pid: HashMap<i32, usize> = scan
        .rows
        .iter()
        .enumerate()
        .map(|(i, p)| (p.pid, i))
        .collect();
    let root_of = |mut cur: usize| -> usize {
        for _ in 0..scan.rows.len() {
            let p = &scan.rows[cur];
            if p.ppid == p.pid {
                break;
            }
            match by_pid.get(&p.ppid) {
                Some(&par) if par != cur => cur = par,
                _ => break,
            }
        }
        cur
    };
    let q = query.trim().to_lowercase();
    let qpid = q.parse::<i32>().ok();
    let mut groups: Vec<Group> = Vec::new();
    let mut slots: HashMap<usize, usize> = HashMap::new();
    for (i, p) in scan.rows.iter().enumerate() {
        let root = root_of(i);
        let pos = match slots.get(&root) {
            Some(&pos) => pos,
            None => {
                let pos = groups.len();
                slots.insert(root, pos);
                groups.push(Group {
                    root,
                    members: Vec::new(),
                    footprint: 0,
                    resident: 0,
                    threads: 0,
                    cpu: None,
                    read: None,
                    write: None,
                });
                pos
            }
        };
        let g = &mut groups[pos];
        // Filter is per group: include a member's values only when the
        // group matches, and always track membership for the detail list.
        g.members.push(i);
        g.footprint = g.footprint.saturating_add(p.footprint);
        g.resident = g.resident.saturating_add(p.resident_bytes);
        g.threads = g.threads.saturating_add(p.threads);
        if let Ok(n) = p.cpu_percent {
            g.cpu = Some(g.cpu.unwrap_or(0.) + n);
        }
        if let Ok(r) = p.throughput {
            g.read = Some(g.read.unwrap_or(0.) + r.read);
            g.write = Some(g.write.unwrap_or(0.) + r.write);
        }
    }
    if q.is_empty() {
        return groups;
    }
    groups.retain(|g| {
        g.members.iter().any(|&i| {
            let p = &scan.rows[i];
            qpid == Some(p.pid) || p.name.to_lowercase().contains(&q)
        })
    });
    groups
}

fn compare_group(scan: &Processes, a: &Group, b: &Group, column: usize) -> Ordering {
    let rate = |g: &Group, write: bool| match (g.read, g.write) {
        (Some(r), Some(w)) => {
            if write {
                w
            } else {
                r
            }
        }
        _ => f64::NEG_INFINITY,
    };
    match column {
        0 => scan.rows[a.root]
            .name
            .to_lowercase()
            .cmp(&scan.rows[b.root].name.to_lowercase()),
        2 => a
            .cpu
            .unwrap_or(f64::NEG_INFINITY)
            .total_cmp(&b.cpu.unwrap_or(f64::NEG_INFINITY)),
        4 => a.threads.cmp(&b.threads),
        5 => rate(a, false).total_cmp(&rate(b, false)),
        6 => rate(a, true).total_cmp(&rate(b, true)),
        _ => a.footprint.cmp(&b.footprint),
    }
}

pub(crate) fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = n as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn cpu_time(ns: u64) -> String {
    let s = ns / 1_000_000_000;
    format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
}

fn storage(ui: &mut Ui<'_>, disk: &Disk) {
    const ORANGE: Color = Color::hex(0xd97706);
    const TEAL: Color = Color::hex(0x17aa92);
    let gib = |bytes: u64| bytes as f64 / 1073741824.;
    ui.row().w_fill().gap(12).children(|ui| {
        ui.card().w_fill().h(180).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.icon(IconName::HardDrive).size(18).text_color(ORANGE);
                ui.column().gap(0).children(|ui| {
                    ui.text("数据卷").font_bold();
                    ui.text("/System/Volumes/Data").text_sm().muted();
                });
                ui.spacer();
                if let Ok(c) = &disk.capacity {
                    ui.heading(format!("{:.0} GiB", gib(c.available)));
                }
            });
            match &disk.capacity {
                Ok(c) => {
                    ui.canvas(Sizing::FILL, 8).paint(|p| {
                        let (w, h) = p.size();
                        p.rounded(Rect::new(0., 0., w, h), h / 2., p.theme().muted);
                        let width = w * (c.used as f32 / c.total.max(1) as f32).clamp(0., 1.);
                        if width > 0. {
                            p.rounded(Rect::new(0., 0., width.max(h), h), h / 2., ORANGE);
                        }
                    });
                    ui.row().w_fill().items_center().gap(12).children(|ui| {
                        stat(ui, "已分配", format!("{:.1} GiB", gib(c.used)));
                        ui.spacer();
                        stat(ui, "可用", format!("{:.1} GiB", gib(c.available)));
                    });
                    ui.text(format!(
                        "{} · 共 {:.1} GiB",
                        c.filesystem.to_ascii_uppercase(),
                        gib(c.total)
                    ))
                    .text_sm()
                    .muted();
                }
                Err(_) => {
                    ui.text("容量信息暂不可用").text_sm().muted();
                }
            }
        });
        ui.card().w_fill().h(180).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.icon(IconName::Server).size(18).text_color(TEAL);
                ui.column().gap(0).children(|ui| {
                    ui.text("磁盘读写").font_bold();
                    ui.text("全部卷与设备").text_sm().muted();
                });
                ui.spacer();
                if let Ok(drivers) = &disk.devices {
                    ui.badge(format!("{} 个", drivers.len()));
                }
            });
            match disk.throughput {
                Ok(r) => {
                    ui.row().w_fill().gap(12).children(|ui| {
                        metric(ui, "读取", format!("{:.2} MiB/s", r.read / 1048576.), TEAL);
                        metric(
                            ui,
                            "写入",
                            format!("{:.2} MiB/s", r.write / 1048576.),
                            ORANGE,
                        );
                    });
                }
                Err(Issue::Baseline | Issue::Stale | Issue::Reset) => {
                    ui.text("正在计算速率…").text_sm().muted();
                }
                Err(_) => {
                    ui.text("读写信息暂不可用").text_sm().muted();
                }
            }
        });
    });
}

fn stat(ui: &mut Ui<'_>, label: &str, value: impl std::fmt::Display) {
    ui.row().gap(4).items_center().children(|ui| {
        ui.text(label).text_sm().muted();
        ui.text(value).text_sm().font_bold();
    });
}

fn metric(ui: &mut Ui<'_>, label: &str, value: impl std::fmt::Display, color: Color) {
    ui.column().w_fill().gap(1).children(|ui| {
        ui.text(label).text_sm().muted();
        ui.heading(value).text_color(color);
    });
}

fn hardware(ui: &mut Ui<'_>, h: &lull_model::Hardware) {
    const GREEN: Color = Color::hex(0x22a06b);
    const ORANGE: Color = Color::hex(0xd97706);
    const PURPLE: Color = Color::hex(0x8b5cf6);
    const TEAL: Color = Color::hex(0x17aa92);
    let display = |value: lull_model::Metric<String>| match value {
        Ok(s) => s,
        Err(Issue::Baseline | Issue::Stale | Issue::Reset) => "读取中".into(),
        Err(Issue::NoTicks) => "暂无变化".into(),
        Err(Issue::Unsupported) => "不可用".into(),
        Err(Issue::PermissionDenied) => "不可用".into(),
        Err(_) => "不可用".into(),
    };
    let watts = |v: lull_model::Metric<f64>| display(v.map(|n| format!("{n:.2} W")));
    let temp = |v: lull_model::Metric<f64>| display(v.map(|n| format!("{n:.1} °C")));
    let thermal = h.thermal.map(|state| {
        use lull_model::Thermal::*;
        match state {
            Nominal => "正常",
            Fair => "轻度",
            Serious => "严重",
            Critical => "危急",
        }
        .to_owned()
    });
    ui.row().w_fill().gap(12).children(|ui| {
        ui.card().w_fill().h(170).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.icon(IconName::Zap).size(18).text_color(PURPLE);
                ui.column().gap(0).children(|ui| {
                    ui.text("GPU").font_bold();
                    ui.text("图形处理器").text_sm().muted();
                });
                ui.spacer();
                ui.heading(display(h.gpu_driver_percent.map(|v| format!("{v}%"))));
            });
            ui.column().w_fill().gap(6).children(|ui| {
                hw_stat(
                    ui,
                    "占用内存",
                    display(
                        h.gpu_system_bytes
                            .map(|v| format!("{:.1} MiB", v as f64 / 1048576.)),
                    ),
                );
                hw_stat(
                    ui,
                    "平均频率",
                    display(h.gpu_active_mhz.map(|v| format!("约 {v:.0} MHz"))),
                );
            });
        });
        ui.card().w_fill().h(170).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.icon(IconName::Cpu).size(18).text_color(TEAL);
                ui.column().gap(0).children(|ui| {
                    ui.text("神经网络引擎").font_bold();
                    ui.text("ANE").text_sm().muted();
                });
                ui.spacer();
                ui.heading(display(
                    h.ane_power_state
                        .map(|v| if v == 0 { "关闭" } else { "开启" }.to_string()),
                ));
            });
            ui.column().w_fill().gap(6).children(|ui| {
                hw_stat(
                    ui,
                    "使用率",
                    display(h.ane_activity_percent.map(|v| format!("{v:.1}%"))),
                );
            });
            ui.text("ANE 使用率暂不可用。").text_sm().muted();
        });
    });
    ui.row().w_fill().gap(12).children(|ui| {
        ui.card().w_fill().h(170).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.icon(IconName::Flame).size(18).text_color(ORANGE);
                ui.column().gap(0).children(|ui| {
                    ui.text("热状态与功耗").font_bold();
                    ui.text("实时读数").text_sm().muted();
                });
                ui.spacer();
                ui.badge(display(thermal));
            });
            ui.column().w_fill().gap(6).children(|ui| {
                hw_stat(
                    ui,
                    "风扇",
                    display(
                        h.sensors
                            .and_then(|s| s.first_fan_rpm)
                            .map(|n| format!("{n:.0} RPM")),
                    ),
                );
                hw_stat(
                    ui,
                    "平均温度",
                    format!(
                        "CPU {} · GPU {}",
                        temp(h.sensors.and_then(|s| s.cpu_mean_c)),
                        temp(h.sensors.and_then(|s| s.gpu_mean_c))
                    ),
                );
                hw_stat(
                    ui,
                    "平均功耗",
                    format!("CPU {} · GPU {}", watts(h.cpu_watts), watts(h.gpu_watts)),
                );
                hw_stat(
                    ui,
                    "整机功耗",
                    watts(h.sensors.and_then(|s| s.system_watts)),
                );
            });
        });
        ui.card().w_fill().h(170).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.icon(IconName::Battery).size(18).text_color(GREEN);
                ui.column().gap(0).children(|ui| {
                    ui.text("内置电池").font_bold();
                    ui.text("电源状态").text_sm().muted();
                });
                ui.spacer();
                match h.battery {
                    Ok(b) => {
                        ui.heading(display(b.percent.map(|v| format!("{v:.0}%"))));
                    }
                    Err(_) => {
                        ui.heading("—");
                    }
                }
            });
            match h.battery {
                Ok(b) => {
                    ui.column().w_fill().gap(6).children(|ui| {
                        hw_stat(
                            ui,
                            "状态",
                            format!(
                                "{} · {}",
                                display(
                                    b.external.map(|v| if v {
                                        "外接电源"
                                    } else {
                                        "电池供电"
                                    }
                                    .to_owned())
                                ),
                                display(
                                    b.charging
                                        .map(|v| if v { "充电中" } else { "未充电" }.to_owned())
                                )
                            ),
                        );
                        hw_stat(ui, "功率", watts(b.watts_abs));
                        hw_stat(
                            ui,
                            "预计剩余",
                            b.remaining_minutes.map_or_else(
                                |_| "不可用".into(),
                                |m| format!("{} 小时 {} 分", m / 60, m % 60),
                            ),
                        );
                        hw_stat(
                            ui,
                            "健康度",
                            b.health_percent
                                .map_or_else(|_| "不可用".into(), |v| format!("{v:.0}%")),
                        );
                    });
                }
                Err(e) => {
                    ui.text(display(Err(e))).text_sm().muted();
                }
            }
        });
    });
}

fn hw_stat(ui: &mut Ui<'_>, label: &str, value: impl std::fmt::Display) {
    ui.row().w_fill().items_center().gap(8).children(|ui| {
        ui.text(label).text_sm().muted();
        ui.spacer();
        ui.text(value).text_sm().font_bold();
    });
}
