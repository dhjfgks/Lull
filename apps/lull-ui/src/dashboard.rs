use crate::activity::{Activity, Page};
use crate::version::Channel;
use cpui::{Bitmap, Color, IconName, Rect, Sizing, Style, Ui};
use lull_core::history::History;
use lull_model::{Detail, Metric, OverviewDetail, Snapshot, Traffic};
use std::{fmt, sync::OnceLock};
mod trends;

const BLUE: Color = Color::hex(0x4189e5);
const TEAL: Color = Color::hex(0x17aa92);
const GREEN: Color = Color::hex(0x22a06b);
const ORANGE: Color = Color::hex(0xd97706);
const PURPLE: Color = Color::hex(0x8b5cf6);
const RED: Color = Color::hex(0xd64845);

fn app_icon() -> Option<&'static Bitmap> {
    static ICON: OnceLock<Option<Bitmap>> = OnceLock::new();
    ICON.get_or_init(|| Bitmap::from_png(include_bytes!("../AppIcon-brand.png")).ok())
        .as_ref()
}

fn page_title(page: Page) -> &'static str {
    match page {
        Page::Overview | Page::Popover => "概览",
        Page::Processes => "进程",
        Page::Disk => "磁盘",
        Page::History => "历史",
        Page::Hardware => "硬件",
        Page::Settings => "设置",
    }
}

fn page_subtitle(page: Page, eco: bool, focused: bool) -> &'static str {
    match page {
        Page::Overview | Page::Popover if eco => "节能更新 · 每 3 秒",
        Page::Overview | Page::Popover if focused => "实时更新 · 每秒",
        Page::Overview | Page::Popover => "后台更新 · 每 3 秒",
        Page::Processes => "进程与资源 · 每 5 秒",
        Page::Disk => "容量与磁盘活动",
        Page::History => "最近 60 秒的内存、压力与网络",
        Page::Hardware => "温度、功耗、电池与传感器 · 约 10 秒",
        Page::Settings => "菜单栏与更新偏好",
    }
}

fn card_head(
    ui: &mut Ui<'_>,
    icon: IconName,
    color: Color,
    title: &str,
    subtitle: &str,
    right: impl FnOnce(&mut Ui<'_>),
) {
    ui.row().w_fill().items_center().children(|ui| {
        ui.icon(icon).size(18).text_color(color);
        ui.column().gap(0).children(|ui| {
            ui.text(title).font_bold();
            ui.text(subtitle).text_sm().muted();
        });
        ui.spacer();
        right(ui);
    });
}

fn stat_text(ui: &mut Ui<'_>, label: &str, value: impl fmt::Display) {
    ui.row().gap(4).items_center().children(|ui| {
        ui.text(label).text_sm().muted();
        ui.text(value).text_sm().font_bold();
    });
}

fn usage_bar(ui: &mut Ui<'_>, fraction: f64, color: Color) {
    ui.canvas(Sizing::FILL, 7).paint(|p| {
        let (w, h) = p.size();
        p.rounded(Rect::new(0., 0., w, h), h / 2., p.theme().muted);
        let width = w * fraction.clamp(0., 1.) as f32;
        if width > 0. {
            p.rounded(Rect::new(0., 0., width.max(h), h), h / 2., color);
        }
    });
}

fn big_metric(ui: &mut Ui<'_>, label: &str, value: impl fmt::Display, color: Color) {
    ui.column().w_fill().gap(1).children(|ui| {
        ui.text(label).text_sm().muted();
        ui.heading(value).text_color(color);
    });
}

fn card_missing(ui: &mut Ui<'_>, icon: IconName, color: Color, title: &str) {
    card_head(ui, icon, color, title, "正在读取…", |_| {});
}

#[derive(Default)]
pub struct Dashboard {
    pub settings: crate::settings::Settings,
    history: History,
    field: trends::MemoryField,
    options: Vec<(u16, String)>,
    selected: u16,
    pub eco: bool,
    pub activity: Activity,
    pub update: crate::update::UpdateState,
}

impl Dashboard {
    pub fn clear(&mut self) {
        self.history.clear();
        self.options.clear();
    }
    pub fn accept(&mut self, s: &Snapshot) {
        if !self.history.record(s) {
            return;
        }
        if let Ok(links) = &s.network {
            if self.options.len() != links.len()
                || self
                    .options
                    .iter()
                    .zip(links)
                    .any(|((id, n), t)| *id != t.interface.index || *n != t.interface.name)
            {
                self.options.clear();
                self.options.extend(
                    links
                        .iter()
                        .map(|t| (t.interface.index, t.interface.name.clone())),
                );
            }
            if !links.iter().any(|t| t.interface.index == self.selected) {
                self.selected = links
                    .iter()
                    .filter(|t| t.interface.up && !t.interface.loopback)
                    .max_by_key(|t| {
                        let i = &t.interface;
                        (
                            i.name.starts_with("en"),
                            i.counters.rx_packets.saturating_add(i.counters.tx_packets),
                        )
                    })
                    .or(links.first())
                    .map_or(0, |t| t.interface.index);
            }
        }
    }
    pub fn draw(
        &mut self,
        ui: &mut Ui<'_>,
        has_tray: bool,
        snapshot: Option<&Result<Snapshot, String>>,
    ) {
        self.update.poll();
        ui.row().w_fill().h_fill().children(|ui| {
            let mut page = self.activity.page;
            // Definite height from the actual window size: CPUI paints nested
            // widgets offset by any layout growth, so a stretched column (or a
            // fixed height inside a taller window) displaces the sidebar items
            // — visible as the nav jumping on resize. Matching the window
            // keeps the growth delta at zero at any size.
            let win_h = ui.window_size().1;
            ui.column()
                .w(188)
                .h(if win_h > 0. { win_h } else { 720. })
                .p(14)
                .bg_muted()
                .children(|ui| {
                    let t = ui.theme();
                    ui.row().gap(10).items_center().children(|ui| {
                        if let Some(icon) = app_icon() {
                            ui.container(Style::row().w(30).h(30).rounded(8).overflow_hidden())
                                .children(|ui| {
                                    ui.image(icon).alt("Lull").w(30).h(30);
                                });
                        } else {
                            ui.container(
                                Style::row()
                                    .w(30)
                                    .h(30)
                                    .bg(t.accent)
                                    .rounded(8)
                                    .items_center()
                                    .justify_center(),
                            )
                            .children(|ui| {
                                ui.icon(IconName::Moon)
                                    .size(18)
                                    .text_color(t.accent_foreground);
                            });
                        }
                        ui.column().gap(0).children(|ui| {
                            ui.heading("Lull");
                            ui.text("静默系统监视").text_sm().muted();
                        });
                    });
                    ui.column().w_fill().pt(18).gap(2).children(|ui| {
                        ui.sidebar_label("监视");
                        for (target, label, icon) in [
                            (Page::Overview, "概览", IconName::Layers),
                            (Page::Processes, "进程", IconName::List),
                            (Page::Disk, "磁盘", IconName::HardDrive),
                            (Page::History, "历史", IconName::History),
                            (Page::Hardware, "硬件", IconName::Cpu),
                        ] {
                            ui.sidebar_item(&mut page, target, label).icon(icon);
                        }
                    });
                    ui.spacer();
                    ui.column().w_fill().gap(2).children(|ui| {
                        ui.sidebar_label("应用");
                        ui.sidebar_item(&mut page, Page::Settings, "设置")
                            .icon(IconName::Settings);
                        ui.text(crate::version::current().display())
                            .text_sm()
                            .muted();
                    });
                });
            if page != self.activity.page {
                self.activity.page = page;
            }
            ui.column().w_fill().h_fill().p(20).gap(10).children(|ui| {
                ui.row().w_fill().items_center().children(|ui| {
                    ui.column().gap(1).children(|ui| {
                        ui.heading(page_title(self.activity.page));
                        ui.text(page_subtitle(
                            self.activity.page,
                            self.eco,
                            ui.window_focused(),
                        ))
                        .text_sm()
                        .muted();
                    });
                    ui.spacer();
                    if self.activity.page != Page::Settings {
                        if self.eco {
                            ui.badge("节能").warning();
                        } else if ui.window_focused() {
                            ui.badge("实时").success();
                        } else {
                            ui.badge("后台");
                        }
                        ui.select(&mut self.eco, &[(false, "自动"), (true, "节能")])
                            .w(94);
                    }
                });
                ui.separator();
                match snapshot {
                    None => {
                        if self.activity.page == Page::Settings {
                            self.settings_page(ui);
                        } else {
                            ui.text("正在读取系统数据…");
                        }
                    }
                    Some(Err(e)) => {
                        if self.activity.page == Page::Settings {
                            self.settings_page(ui);
                        } else {
                            ui.text(e);
                        }
                    }
                    Some(Ok(s)) if self.activity.page == Page::Settings => self.settings_page(ui),
                    Some(Ok(s)) if self.activity.page == Page::History => self.trends(ui, s),
                    Some(Ok(s)) if self.activity.page != Page::Overview => {
                        self.activity.draw(ui, s)
                    }
                    Some(Ok(s)) => {
                        let overview = match &s.detail {
                            Detail::Overview(o) => Some(&**o),
                            _ => None,
                        };
                        ui.row().w_fill().gap(12).children(|ui| {
                            ui.card().h(200).children(|ui| self.cpu(ui, s));
                            ui.card().h(200).children(|ui| memory(ui, s));
                        });
                        ui.row().w_fill().gap(12).children(|ui| {
                            ui.card()
                                .h(150)
                                .children(|ui| self.network_card(ui, &s.network));
                            ui.card().h(150).children(|ui| match overview {
                                Some(o) => battery_card(ui, o),
                                None => {
                                    card_missing(ui, IconName::Battery, GREEN, "电池");
                                }
                            });
                        });
                        ui.row().w_fill().gap(12).children(|ui| {
                            ui.card().h(150).children(|ui| match overview {
                                Some(o) => disk_card(ui, o),
                                None => {
                                    card_missing(ui, IconName::HardDrive, ORANGE, "磁盘");
                                }
                            });
                            ui.card().h(150).children(|ui| match overview {
                                Some(o) => gpu_card(ui, o),
                                None => {
                                    card_missing(ui, IconName::Zap, PURPLE, "GPU / 能耗");
                                }
                            });
                        });
                    }
                }
                ui.separator();
                self.footer(ui, has_tray);
            });
        });
    }

    fn settings_page(&mut self, ui: &mut Ui<'_>) {
        let before = self.settings;
        ui.row().w_fill().gap(12).children(|ui| {
            ui.card().w_fill().h(270).children(|ui| {
                card_head(
                    ui,
                    IconName::Sidebar,
                    BLUE,
                    "菜单栏",
                    "菜单栏显示方式",
                    |ui| {
                        if self.settings.compact {
                            ui.badge("紧凑单栏").primary();
                        } else {
                            ui.badge("分项");
                        }
                    },
                );
                ui.select(
                    &mut self.settings.compact,
                    &[(true, "紧凑单栏"), (false, "分项")],
                )
                .w(180);
                ui.text("只保留一个状态项，悬停查看概览与详情。")
                    .text_sm()
                    .muted();
                ui.row().gap(6).children(|ui| {
                    ui.badge("电池环");
                    ui.badge("CPU / 内存条");
                    ui.badge("悬停概览");
                });
                ui.text("紧凑单栏会持续刷新活动条；分项「仅图标」在窗口关闭后停止刷新。")
                    .text_sm()
                    .muted();
            });
            self.update_card(ui);
        });
        if !self.settings.compact {
            ui.row().w_fill().gap(12).children(|ui| {
                ui.card().w_fill().h(236).children(|ui| {
                    card_head(
                        ui,
                        IconName::Eye,
                        TEAL,
                        "菜单栏项目",
                        "分项布局",
                        |_| {},
                    );
                    ui.text("关闭的图标会立即从菜单栏隐藏。")
                        .text_sm()
                        .muted();
                    ui.column().gap(6).children(|ui| {
                        ui.checkbox(&mut self.settings.show_cpu, "CPU");
                        ui.checkbox(&mut self.settings.show_memory, "内存");
                        ui.checkbox(&mut self.settings.show_network, "网络");
                        ui.checkbox(&mut self.settings.show_disk, "磁盘");
                        ui.checkbox(&mut self.settings.show_battery, "电池");
                    });
                });
                ui.card().w_fill().h(236).children(|ui| {
                    card_head(
                        ui,
                        IconName::Palette,
                        ORANGE,
                        "显示样式",
                        "数值展示方式",
                        |_| {},
                    );
                    ui.select(
                        &mut self.settings.menu_style,
                        &[
                            (0u8, "仅图标"),
                            (1, "图标 + 数值"),
                            (2, "仅数值"),
                            (3, "文字 + 数值"),
                        ],
                    )
                    .w(180);
                    ui.text("「文字 + 数值」显示为 CPU 42%、内存 63%；显示数值时会在面板关闭后继续后台更新。")
                        .text_sm()
                        .muted();
                });
            });
        }
        if self.settings != before {
            self.settings.save();
        }
    }

    fn update_card(&mut self, ui: &mut Ui<'_>) {
        let status = self.update.status().clone();
        let current = crate::version::current();
        let before_channel = self.settings.update_channel;
        let channel = self.settings.update_channel;
        let can_check = channel != Channel::Dev;
        let subtitle = format!("GitHub Releases · {}", channel.label());
        ui.card().w_fill().h(270).children(|ui| {
            card_head(ui, IconName::Refresh, TEAL, "更新", &subtitle, |ui| {
                ui.badge(current.short());
            });
            ui.row().w_fill().items_center().children(|ui| {
                ui.text("更新通道").text_sm().muted();
                ui.spacer();
                ui.select(
                    &mut self.settings.update_channel,
                    &[
                        (Channel::Stable, "正式版"),
                        (Channel::Preview, "预览版"),
                        (Channel::Dev, "开发版"),
                    ],
                )
                .w(120);
            });
            if self.settings.update_channel != before_channel {
                self.update.reset();
            }
            ui.text("开发版不检查；预览版读取 Atom；正式版只接受正式版本。")
                .text_sm()
                .muted();
            ui.column()
                .w_fill()
                .gap(2)
                .p(10)
                .bg_muted()
                .rounded_md()
                .children(|ui| {
                    if !can_check {
                        ui.text("开发版不检查更新").text_sm().muted();
                        ui.text("选择预览版或正式版通道后可检查。")
                            .text_sm()
                            .muted();
                        return;
                    }
                    match &status {
                        crate::update::UpdateStatus::Idle => {
                            ui.text("尚未检查最新版本").text_sm().muted();
                        }
                        crate::update::UpdateStatus::Checking => {
                            ui.text("正在检查新版本…").text_sm().muted();
                        }
                        crate::update::UpdateStatus::Dev => {
                            ui.text("开发版不检查更新").text_sm().muted();
                        }
                        crate::update::UpdateStatus::NoRelease => {
                            ui.text("尚未发布可用版本").text_sm().muted();
                            ui.text("有新版本时会在这里提示。").text_sm().muted();
                        }
                        crate::update::UpdateStatus::Current => {
                            ui.text("当前已是最新版本").text_sm();
                        }
                        crate::update::UpdateStatus::Available(info) => {
                            ui.text(format!("发现{} v{}", info.channel.label(), info.version))
                                .text_sm();
                            ui.text("打开下载页获取新版本。").text_sm().muted();
                        }
                        crate::update::UpdateStatus::Failed(error) => {
                            let danger = ui.theme().danger;
                            ui.text("检查失败").text_sm().text_color(danger);
                            ui.text(error).text_sm().muted();
                        }
                    }
                });
            ui.text("仅在你点击时联网检查版本。").text_sm().muted();
            ui.row().w_fill().gap(8).children(|ui| {
                if can_check
                    && ui
                        .button("检查更新")
                        .outline()
                        .icon(IconName::Refresh)
                        .loading(matches!(&status, crate::update::UpdateStatus::Checking))
                        .clicked()
                {
                    self.update.check(self.settings.update_channel, ui.waker());
                }
                match &status {
                    crate::update::UpdateStatus::Available(info) => {
                        if ui
                            .button("打开下载页")
                            .primary()
                            .icon(IconName::Download)
                            .clicked()
                        {
                            crate::update::open(&info.page);
                        }
                    }
                    _ => {
                        if ui.button("查看版本记录").ghost().clicked() {
                            crate::update::open(crate::update::RELEASES);
                        }
                    }
                }
            });
        });
    }

    fn footer(&mut self, ui: &mut Ui<'_>, has_tray: bool) {
        let status = self.update.status().clone();
        let current = crate::version::current();
        let channel = self.settings.update_channel;
        let can_check = channel != Channel::Dev;
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text(format!("Lull {}", current.display()))
                .text_sm()
                .muted();
            if channel != current.channel {
                ui.badge(format!("更新：{}", channel.label()));
            }
            match &status {
                crate::update::UpdateStatus::Checking => {
                    ui.badge("检查中").warning();
                }
                crate::update::UpdateStatus::NoRelease => {
                    ui.badge("暂无更新");
                }
                crate::update::UpdateStatus::Current => {
                    ui.badge("已是最新").success();
                }
                crate::update::UpdateStatus::Available(info) => {
                    ui.badge(format!("{} v{} 可用", info.channel.label(), info.version))
                        .primary();
                }
                crate::update::UpdateStatus::Failed(_) => {
                    ui.badge("更新检查失败").danger();
                }
                crate::update::UpdateStatus::Dev => {}
                crate::update::UpdateStatus::Idle => {}
            }
            if !has_tray {
                let danger = ui.theme().danger;
                ui.text("菜单栏不可用").text_sm().text_color(danger);
            }
            ui.spacer();
            if can_check {
                if ui
                    .button("检查更新")
                    .small()
                    .ghost()
                    .icon(IconName::Refresh)
                    .loading(matches!(&status, crate::update::UpdateStatus::Checking))
                    .clicked()
                {
                    self.update.check(self.settings.update_channel, ui.waker());
                }
            } else {
                ui.text("开发版不检查更新").text_sm().muted();
            }
            if ui.button("退出 Lull").small().outline().clicked() {
                ui.quit();
            }
        });
    }

    fn cpu(&self, ui: &mut Ui<'_>, s: &Snapshot) {
        let cpu = s.cpu.as_ref().ok();
        let temp = cpu_temp(s);
        let subtitle = cpu.map_or_else(
            || "总使用率".to_string(),
            |c| match temp {
                Some(t) => format!("总使用率 · {} 核 · {t:.0} °C", c.cores.len()),
                None => format!("总使用率 · {} 核", c.cores.len()),
            },
        );
        card_head(ui, IconName::Cpu, BLUE, "CPU", &subtitle, |ui| match cpu {
            Some(c) => {
                ui.heading(format!("{:.1}%", c.total.busy));
            }
            None => {
                ui.heading("—");
            }
        });
        self.cpu_plot(ui, s);
        if let Some(c) = cpu {
            let t = c.total;
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text("单核").text_sm().muted();
                core_bars(ui, &c.cores);
            });
            ui.row().w_fill().items_center().gap(12).children(|ui| {
                stat_text(ui, "用户", format!("{:.1}%", t.user + t.nice));
                stat_text(ui, "系统", format!("{:.1}%", t.system));
                stat_text(ui, "空闲", format!("{:.1}%", t.idle));
            });
        } else {
            ui.text("正在读取 CPU 数据…").text_sm().muted();
        }
    }

    fn network(&mut self, ui: &mut Ui<'_>, network: &Metric<Vec<Traffic>>) {
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.icon(IconName::Wifi).size(18).text_color(TEAL);
            ui.text("网络").font_bold();
            ui.spacer();
            if network.is_ok() {
                ui.select(&mut self.selected, &self.options).w(142);
            }
        });
        self.network_body(ui, network);
    }

    fn network_card(&mut self, ui: &mut Ui<'_>, network: &Metric<Vec<Traffic>>) {
        card_head(ui, IconName::Wifi, TEAL, "网络", "实时吞吐", |ui| {
            if network.is_ok() {
                ui.select(&mut self.selected, &self.options).w(130);
            }
        });
        self.network_body(ui, network);
    }

    fn network_body(&self, ui: &mut Ui<'_>, network: &Metric<Vec<Traffic>>) {
        match network {
            Err(_) => {
                ui.text("网络信息暂不可用").text_sm().muted();
            }
            Ok(links) => {
                if let Some(t) = links.iter().find(|t| t.interface.index == self.selected) {
                    if !t.interface.up {
                        ui.text("接口未启用").text_sm().muted();
                    } else if let Ok(rate) = t.bytes_per_second {
                        ui.row().w_fill().gap(12).children(|ui| {
                            big_metric(ui, "↓ 下载", Speed(rate.down), TEAL);
                            big_metric(ui, "↑ 上传", Speed(rate.up), BLUE);
                        });
                        ui.text(format!("当前接口：{}", t.interface.name))
                            .text_sm()
                            .muted();
                    } else {
                        ui.text("正在计算速率…").text_sm().muted();
                    }
                } else {
                    ui.text("没有可用接口").text_sm().muted();
                }
            }
        }
    }
}

struct Speed(f64);
impl fmt::Display for Speed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut n = self.0;
        for unit in ["B/s", "KiB/s", "MiB/s"] {
            if n < 1024. {
                return write!(f, "{n:.1} {unit}");
            }
            n /= 1024.;
        }
        write!(f, "{n:.1} GiB/s")
    }
}

fn cpu_temp(s: &Snapshot) -> Option<f64> {
    let hardware = match &s.detail {
        Detail::Overview(o) => &o.hardware,
        Detail::Popover(p) => &p.hardware,
        _ => return None,
    };
    hardware.sensors.as_ref().ok()?.cpu_mean_c.ok()
}

fn core_bars(ui: &mut Ui<'_>, cores: &[Metric<lull_model::Load>]) {
    let loads: Vec<f64> = cores
        .iter()
        .filter_map(|core| core.as_ref().ok())
        .map(|load| load.busy)
        .collect();
    if loads.is_empty() {
        ui.text("—").text_sm().muted();
        return;
    }
    ui.canvas(Sizing::FILL, 10).paint(|p| {
        let (w, h) = p.size();
        let gap = 2.0_f32;
        let bar = ((w - gap * (loads.len().saturating_sub(1)) as f32) / loads.len() as f32).max(1.);
        for (i, load) in loads.iter().enumerate() {
            let x = i as f32 * (bar + gap);
            p.rounded(Rect::new(x, 0., bar, h), h / 2., p.theme().muted);
            let width = (bar * (load / 100.).clamp(0., 1.) as f32).max(h);
            let color = if *load >= 90. {
                RED
            } else if *load >= 75. {
                ORANGE
            } else {
                BLUE
            };
            p.rounded(Rect::new(x, 0., width, h), h / 2., color);
        }
    });
}

fn pressure_chip(ui: &mut Ui<'_>, level: Metric<lull_model::Pressure>) {
    match level {
        Ok(lull_model::Pressure::Normal) => {
            ui.badge("压力正常").success();
        }
        Ok(lull_model::Pressure::Warning) => {
            ui.badge("压力警告").warning();
        }
        Ok(lull_model::Pressure::Critical) => {
            ui.badge("压力严重").danger();
        }
        Err(_) => {
            ui.badge("压力 —");
        }
    }
}

fn battery_card(ui: &mut Ui<'_>, o: &OverviewDetail) {
    let battery = o.hardware.battery.as_ref().ok();
    card_head(
        ui,
        IconName::Battery,
        GREEN,
        "电池",
        "电源状态",
        |ui| match battery {
            Some(b) => {
                ui.heading(format!("{:.0}%", b.percent.unwrap_or(f64::NAN)));
            }
            None => {
                ui.heading("—");
            }
        },
    );
    let Some(b) = battery else {
        ui.text("电池不可用").text_sm().muted();
        return;
    };
    let level = b.percent.ok().unwrap_or(0.0) / 100.0;
    let color = if b.external.unwrap_or(false) {
        GREEN
    } else if level <= 0.2 {
        Color::hex(0xd64845)
    } else {
        GREEN
    };
    usage_bar(ui, level, color);
    let state = if b.external.unwrap_or(false) {
        if b.charging.unwrap_or(false) {
            "外接电源 · 充电中"
        } else {
            "外接电源"
        }
    } else {
        "电池供电"
    };
    let remain = b.remaining_minutes.map_or_else(
        |_| "—".to_string(),
        |m| {
            if m > 0 {
                format!("{} h {} min", m / 60, m % 60)
            } else {
                "—".to_string()
            }
        },
    );
    let health = b
        .health_percent
        .map_or_else(|_| "—".to_string(), |v| format!("{v:.0}%"));
    let watts = b
        .watts_abs
        .map_or_else(|_| "—".to_string(), |v| format!("{v:.1} W"));
    ui.row().w_fill().items_center().gap(12).children(|ui| {
        stat_text(ui, "状态", state);
        ui.spacer();
        stat_text(ui, "剩余", remain);
        ui.spacer();
        stat_text(ui, "健康度", health);
    });
    ui.text(format!("功耗 {watts}")).text_sm().muted();
}

fn disk_card(ui: &mut Ui<'_>, o: &OverviewDetail) {
    let cap = o.disk.capacity.as_ref().ok();
    card_head(
        ui,
        IconName::HardDrive,
        ORANGE,
        "磁盘",
        "数据卷",
        |ui| match cap {
            Some(c) => {
                ui.heading(format!("{:.0} GiB", gib(c.available)));
            }
            None => {
                ui.heading("—");
            }
        },
    );
    if let Some(c) = cap {
        usage_bar(ui, c.used as f64 / c.total.max(1) as f64, ORANGE);
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            stat_text(ui, "已分配", format!("{:.1} GiB", gib(c.used)));
            ui.spacer();
            stat_text(ui, "可用", format!("{:.1} GiB", gib(c.available)));
        });
        ui.text(format!(
            "{} · 共 {:.1} GiB",
            c.filesystem.to_ascii_uppercase(),
            gib(c.total)
        ))
        .text_sm()
        .muted();
    } else {
        ui.text("容量不可用").text_sm().muted();
    }
    match &o.disk.throughput {
        Ok(t) => {
            ui.row().w_fill().items_center().gap(12).children(|ui| {
                stat_text(ui, "读取", format!("{}/s", disk_bytes(t.read)));
                ui.spacer();
                stat_text(ui, "写入", format!("{}/s", disk_bytes(t.write)));
            });
        }
        Err(_) => {
            ui.text("正在读取…").text_sm().muted();
        }
    }
}

fn gpu_card(ui: &mut Ui<'_>, o: &OverviewDetail) {
    let h = &o.hardware;
    card_head(
        ui,
        IconName::Zap,
        PURPLE,
        "GPU / 能耗",
        "GPU 状态",
        |ui| {
            ui.heading(
                h.gpu_driver_percent
                    .map_or_else(|_| "—".to_string(), |v| format!("{v}%")),
            );
        },
    );
    ui.row().w_fill().items_center().gap(12).children(|ui| {
        stat_text(
            ui,
            "CPU 功耗",
            h.cpu_watts
                .map_or_else(|_| "—".to_string(), |v| format!("{v:.2} W")),
        );
        ui.spacer();
        stat_text(
            ui,
            "GPU 功耗",
            h.gpu_watts
                .map_or_else(|_| "—".to_string(), |v| format!("{v:.2} W")),
        );
    });
    let temp = |v: Option<f64>| v.map_or_else(|| "—".to_string(), |v| format!("{v:.0} °C"));
    ui.text(format!(
        "温度 CPU {} · GPU {} · 整机 {}",
        temp(h.sensors.as_ref().ok().and_then(|s| s.cpu_mean_c.ok())),
        temp(h.sensors.as_ref().ok().and_then(|s| s.gpu_mean_c.ok())),
        h.sensors
            .as_ref()
            .ok()
            .and_then(|s| s.system_watts.ok())
            .map_or_else(|| "—".to_string(), |v| format!("{v:.1} W"))
    ))
    .text_sm()
    .muted();
}

fn disk_bytes(v: f64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = v.max(0.0);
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

fn gib(n: u64) -> f64 {
    n as f64 / 1_073_741_824.0
}

fn memory(ui: &mut Ui<'_>, s: &Snapshot) {
    let m = &s.memory;
    let total = m.total.ok();
    card_head(ui, IconName::Layers, TEAL, "内存", "物理内存", |ui| {
        pressure_chip(ui, m.pressure);
        match total {
            Some(n) => {
                ui.text(format!("{:.1} GiB", gib(n))).font_bold();
            }
            None => {
                ui.text("—").font_bold();
            }
        }
    });
    match &m.vm {
        Ok(v) => {
            // Independent scales: VM categories may overlap and need not sum to RAM.
            ui.column().w_fill().gap(6).children(|ui| {
                for (label, n, color) in [
                    ("活跃", v.active, BLUE),
                    ("非活跃", v.inactive, Color::hex(0x8795ad)),
                    ("锁定", v.wired, Color::hex(0x9a7ad9)),
                    ("压缩", v.compressed, TEAL),
                ] {
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        ui.text(label).w(46).text_sm();
                        if let Some(total) = total
                            && total > 0
                        {
                            ui.column().w_fill().children(|ui| {
                                usage_bar(ui, n as f64 / total as f64, color);
                            });
                        } else {
                            ui.spacer();
                        }
                        ui.text(format!("{:.2} GiB", gib(n)))
                            .w(64)
                            .text_sm()
                            .muted();
                    });
                }
            });
            ui.row().w_fill().items_center().gap(12).children(|ui| {
                stat_text(ui, "空闲", format!("{:.1}G", gib(v.free)));
                ui.spacer();
                stat_text(ui, "可清除", format!("{:.1}G", gib(v.purgeable)));
                ui.spacer();
                match &m.swap {
                    Ok(swap) => {
                        stat_text(
                            ui,
                            "交换",
                            format!("{:.1}/{:.1}G", gib(swap.used), gib(swap.total)),
                        );
                    }
                    Err(_) => {
                        stat_text(ui, "交换", "—");
                    }
                }
            });
        }
        Err(_) => {
            ui.text("内存信息暂不可用").text_sm().muted();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn binary_units() {
        assert_eq!(Speed(1024.).to_string(), "1.0 KiB/s");
        assert_eq!(Speed(0.).to_string(), "0.0 B/s");
    }
}

#[cfg(test)]
mod layout {
    use super::*;
    use cpui_test::{Harness, Role, Setup};
    use std::time::Duration;
    struct Preview(Dashboard, Result<Snapshot, String>);
    impl cpui::App for Preview {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            self.0.draw(ui, true, Some(&self.1));
        }
    }

    #[test]
    fn minimum_size_keeps_controls_visible() {
        let host = lull_macos::Host::new().unwrap();
        let mut baseline = lull_core::Baseline::default();
        let mut interfaces = lull_macos::Interfaces::default();
        let mut net = lull_core::NetworkBaseline::default();
        let period = Duration::from_secs(1);
        let _ = baseline.sample(host.stamp(), host.ticks(), period);
        let _ = net.sample(host.stamp(), interfaces.read(), period);
        let mut view = Dashboard::default();
        std::thread::sleep(Duration::from_millis(200));
        let stamp = host.stamp();
        let s = Snapshot {
            detail: Default::default(),
            stamp,
            cpu: baseline.sample(stamp, host.ticks(), period),
            network: net.sample(stamp, interfaces.read(), period),
            memory: host.memory(),
        };
        view.accept(&s);
        let mut h = Harness::with(
            Setup::new().fonts(cpui::FontSet::default()).size(800, 720),
            Preview(view, Ok(s)),
        );
        h.frame();
        for page in [
            Page::Overview,
            Page::History,
            Page::Processes,
            Page::Disk,
            Page::Hardware,
        ] {
            h.app.0.activity.page = page;
            h.app.1.as_mut().unwrap().detail =
                crate::sampler::Details::default().sample(&host, page, period);
            h.frame();
            h.frame();
            let r = h.get(Role::Button, "退出 Lull").rect();
            assert!(r.y + r.h <= 720. && r.x + r.w <= 800., "{page:?} {r:?}");
        }
    }
}
