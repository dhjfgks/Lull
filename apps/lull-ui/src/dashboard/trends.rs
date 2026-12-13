//! The overview and history page share a real-time x axis and gap handling.
use super::{BLUE, Dashboard, Speed, TEAL, gib};
use cpui::{Color, IconName, Rect, Sizing, Ui};
use lull_core::history::{Point, Series, WINDOW};
use lull_model::{Metric, Pressure, Snapshot};
use std::time::Duration;

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum MemoryField {
    #[default]
    Active,
    Wired,
    Compressed,
    Swap,
}
impl MemoryField {
    fn bytes(self, p: &Point) -> Option<u64> {
        match self {
            Self::Active => p.active,
            Self::Wired => p.wired,
            Self::Compressed => p.compressed,
            Self::Swap => p.swap,
        }
    }
}

pub(super) fn pressure(ui: &mut Ui<'_>, level: Metric<Pressure>) {
    ui.text(match level {
        Ok(Pressure::Normal) => "内存压力：正常",
        Ok(Pressure::Warning) => "内存压力：警告",
        Ok(Pressure::Critical) => "内存压力：严重",
        Err(_) => "内存压力：不可用",
    });
}

fn x(now: Duration, t: Duration, w: f32) -> f32 {
    3. + (w - 6.) * (1. - now.saturating_sub(t).as_secs_f32() / WINDOW.as_secs_f32())
}

fn chart<T, const N: usize>(
    ui: &mut Ui<'_>,
    series: &Series<T>,
    now: Duration,
    scale: f64,
    height: f32,
    colors: [Color; N],
    values: impl Fn(&T) -> [Option<f64>; N],
) {
    ui.canvas(Sizing::FILL, height).paint(|p| {
        let (w, h) = p.size();
        if w < 8. || h < 8. {
            return;
        }
        let grid = p.theme().border_strong;
        for i in 0..=4 {
            let y = 3. + (h - 6.) * i as f32 / 4.;
            p.line((0., y), (w, y), 0.5, grid);
        }
        let mut prev = [None; N];
        for (time, v) in series {
            let x = x(now, *time, w);
            for (i, n) in values(v).into_iter().enumerate() {
                let point = n.map(|n| (x, 3. + (h - 6.) * (1. - (n / scale).clamp(0., 1.) as f32)));
                if let (Some(a), Some(b)) = (prev[i], point) {
                    p.line(a, b, 2., colors[i]);
                }
                prev[i] = point;
            }
        }
        for (color, end) in colors.into_iter().zip(prev) {
            if let Some((x, y)) = end {
                p.rounded(Rect::new(x - 3., y - 3., 6., 6.), 3., color);
            }
        }
    });
}

impl Dashboard {
    pub(super) fn cpu_plot(&self, ui: &mut Ui<'_>, s: &Snapshot) {
        chart(
            ui,
            self.history.points(),
            s.stamp.continuous,
            100.,
            56.,
            [BLUE],
            |p| [p.cpu],
        );
    }
    pub(super) fn trends(&mut self, ui: &mut Ui<'_>, s: &Snapshot) {
        let now = s.stamp.continuous;
        let series = self.history.points();
        ui.card().w_fill().h(260).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.icon(IconName::Layers).size(18).text_color(BLUE);
                ui.column().gap(0).children(|ui| {
                    ui.text("内存历史").font_bold();
                    ui.text("最近 60 秒").text_sm().muted();
                });
                ui.spacer();
                pressure(ui, s.memory.pressure);
            });
            let pressure_series = series;
            // Discrete pressure samples, not a synthetic percentage or an interpolated curve.
            ui.canvas(Sizing::FILL, 10).paint(|p| {
                let (w, h) = p.size();
                if w < 8. {
                    return;
                }
                for (t, point) in pressure_series {
                    let color = match point.pressure {
                        Some(Pressure::Normal) => TEAL,
                        Some(Pressure::Warning) => Color::hex(0xd79423),
                        Some(Pressure::Critical) => Color::hex(0xd64845),
                        None => continue,
                    };
                    p.rect(Rect::new(x(now, *t, w) - 2., 0., 4., h), color);
                }
            });
            ui.row().w_fill().items_center().children(|ui| {
                ui.select(
                    &mut self.field,
                    &[
                        (MemoryField::Active, "活跃内存"),
                        (MemoryField::Wired, "锁定内存"),
                        (MemoryField::Compressed, "压缩内存"),
                        (MemoryField::Swap, "交换空间已用"),
                    ],
                )
                .w(156);
                ui.spacer();
                if let Some(n) = series.back().and_then(|(_, p)| self.field.bytes(p)) {
                    ui.text(format_args!("当前 {:.2} GiB", gib(n))).font_bold();
                } else {
                    ui.text("当前不可用").text_sm().muted();
                }
            });
            let peak = series
                .iter()
                .filter_map(|(_, p)| self.field.bytes(p))
                .max()
                .unwrap_or(0);
            let scale = gib(peak).ceil().max(1.);
            chart(ui, series, now, scale, 76., [BLUE], |p| {
                [self.field.bytes(p).map(gib)]
            });
            ui.text(format_args!("纵轴 0–{scale:.0} GiB"))
                .text_sm()
                .muted();
        });
        ui.card().w_fill().h(260).children(|ui| {
            self.network(ui, &s.network);
            if let Some(samples) = self.history.link(self.selected) {
                let max = samples
                    .iter()
                    .filter_map(|(_, r)| r.map(|v| v.down.max(v.up)))
                    .fold(1., f64::max);
                chart(ui, samples, now, max, 76., [TEAL, BLUE], |r| {
                    [r.map(|v| v.down), r.map(|v| v.up)]
                });
                ui.text(format_args!("下载 / 上传   ·   纵轴 0–{}", Speed(max)))
                    .text_sm()
                    .muted();
            } else if s.network.is_ok() {
                ui.text("此接口暂无历史").text_sm().muted();
            }
        });
    }
}
