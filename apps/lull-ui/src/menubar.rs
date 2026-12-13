//! Native menu-bar status item with a transient memory popover.
//!
//! Replaces the CPUI tray (icon/menu only, no popover) with our own
//! `NSStatusItem` + `NSPopover`, the same shape Pulse/Stats use: left
//! click toggles the popover, right/control click shows a small menu.
//! The popover is visible-only sampling: the app-level sampler runs
//! solely while it is shown (see app.rs), so a closed popover costs
//! nothing beyond the dormant status item.
use cpui::{Bitmap, Waker};
use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::NSImage;
use std::{
    cell::{Cell, RefCell},
    sync::{Arc, Mutex, atomic::AtomicBool, mpsc::Sender},
};

#[derive(Debug, Clone)]
pub enum StatusEvent {
    OpenDashboard,
    Quit,
}

pub struct Shared {
    visible: AtomicBool,
    show_retries: std::sync::atomic::AtomicU32,
    kind: std::sync::atomic::AtomicU8,
    compact: AtomicBool,
    tx: Sender<StatusEvent>,
    waker: Mutex<Option<Waker>>,
}
impl Shared {
    fn new(tx: Sender<StatusEvent>, waker: Waker) -> Self {
        Self {
            visible: AtomicBool::new(false),
            show_retries: std::sync::atomic::AtomicU32::new(0),
            kind: std::sync::atomic::AtomicU8::new(255),
            compact: AtomicBool::new(false),
            tx,
            waker: Mutex::new(Some(waker)),
        }
    }
    fn send(&self, ev: StatusEvent) {
        let _ = self.tx.send(ev);
        if let Some(w) = self.waker.lock().unwrap().as_ref() {
            w.wake();
        }
    }
    fn wake(&self) {
        if let Some(w) = self.waker.lock().unwrap().as_ref() {
            w.wake();
        }
    }
    fn set_open(&self, kind: Option<u8>) {
        self.kind
            .store(kind.unwrap_or(255), std::sync::atomic::Ordering::Relaxed);
        self.set_visible(kind.is_some());
    }
    fn open_kind(&self) -> Option<u8> {
        let k = self.kind.load(std::sync::atomic::Ordering::Relaxed);
        if k == 255 { None } else { Some(k) }
    }
    fn set_visible(&self, v: bool) {
        self.visible.store(v, std::sync::atomic::Ordering::Relaxed);
        if let Some(w) = self.waker.lock().unwrap().as_ref() {
            w.wake();
        }
    }
}
pub struct TopRow {
    pub name: String,
    pub size_text: String,
    pub icon: Option<Retained<NSImage>>,
}

#[derive(Default)]
pub struct PanelData {
    pub used_text: String,
    pub total_text: String,
    pub badge: String,
    pub badge_ok: bool,
    pub segments: Vec<(String, u64, (u8, u8, u8))>,
    pub history: Vec<(f64, f64, f64)>,
    pub pressure_text: String,
    pub swap_text: String,
    pub pageout_text: String,
    pub top: Vec<TopRow>,
}

// Monochrome waveform: AppKit tints it as a template image.
fn waveform() -> Option<Bitmap> {
    let mut pixels = vec![0u8; 36 * 36 * 4];
    for (i, h) in [5, 10, 15, 7, 4].into_iter().enumerate() {
        for x in 2 + 7 * i..6 + 7 * i {
            for y in 18 - h..18 + h {
                pixels[(y * 36 + x) * 4 + 3] = 255;
            }
        }
    }
    Bitmap::from_rgba(36, 36, pixels)
}
const W: f64 = 330.0;
const H: f64 = 486.0;
const COMPACT_W_PT: f64 = 36.0;
const COMPACT_H_PT: f64 = 24.0;

struct CompactIvars {
    cpu: Cell<f64>,
    memory: Cell<f64>,
    battery: Cell<f64>,
    network: Cell<f64>,
    powered: Cell<bool>,
}
impl Default for CompactIvars {
    fn default() -> Self {
        Self {
            cpu: Cell::new(0.0),
            memory: Cell::new(0.0),
            battery: Cell::new(1.0),
            network: Cell::new(0.0),
            powered: Cell::new(false),
        }
    }
}

objc2::define_class!(
    #[unsafe(super(objc2_app_kit::NSView))]
    #[name = "LullCompactView"]
    #[ivars = CompactIvars]
    struct CompactView;
    impl CompactView {
        #[unsafe(method(hitTest:))]
        fn hit_test(
            &self,
            _point: objc2_foundation::NSPoint,
        ) -> *mut objc2_app_kit::NSView {
            std::ptr::null_mut()
        }
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _rect: objc2_foundation::NSRect) {
            self.paint();
        }
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            self.setNeedsDisplay(true);
        }
    }
);

impl CompactView {
    fn new(mtm: objc2::MainThreadMarker, frame: objc2_foundation::NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(CompactIvars::default());
        unsafe { objc2::msg_send![super(this), initWithFrame: frame] }
    }

    fn set_levels(&self, cpu: f64, memory: f64, battery: f64, network: f64, powered: bool) {
        let iv = self.ivars();
        iv.cpu.set(cpu);
        iv.memory.set(memory);
        iv.battery.set(battery);
        iv.network.set(network);
        iv.powered.set(powered);
        self.setNeedsDisplay(true);
    }

    fn paint(&self) {
        use objc2_app_kit::{NSBezierPath, NSColor, NSLineCapStyle};
        use objc2_foundation::{NSPoint, NSRect, NSSize};

        let bounds = self.bounds();
        let cy = bounds.size.height / 2.0;
        let center = NSPoint::new(10.5, cy);
        let radius = 8.2;
        let iv = self.ivars();
        let ink = NSColor::labelColor();
        let track = ink.colorWithAlphaComponent(0.26);
        let filled = |rect: NSRect, color: &NSColor| {
            let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, 2.0, 2.0);
            color.setFill();
            path.fill();
        };
        let arc = |start: f64, end: f64, color: &NSColor| {
            let path = NSBezierPath::bezierPath();
            path.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle_clockwise(
                center, radius, start, end, true,
            );
            path.setLineWidth(2.2);
            path.setLineCapStyle(NSLineCapStyle::Round);
            color.setStroke();
            path.stroke();
        };

        arc(240.0, -60.0, &track);
        let battery = iv.battery.get().clamp(0.0, 1.0);
        let power_color = if iv.powered.get() {
            NSColor::systemGreenColor()
        } else if battery <= 0.2 {
            NSColor::systemRedColor()
        } else {
            ink.clone()
        };
        if battery > 0.0 {
            arc(240.0, 240.0 - 300.0 * battery, &power_color);
        }

        // Center mark: a small Lull waveform.
        for (i, h) in [4.5f64, 9.0, 11.5, 6.0].into_iter().enumerate() {
            let x = 10.5 - 3.0 + i as f64 * 2.0;
            filled(
                NSRect::new(NSPoint::new(x, cy - h / 2.0), NSSize::new(1.2, h)),
                &ink,
            );
        }

        // Bottom dots: network activity in four steps.
        let level = iv.network.get().clamp(0.0, 1.0);
        for i in 0..4 {
            let angle = (246.0 + i as f64 * 16.0).to_radians();
            let p = NSPoint::new(center.x + 9.2 * angle.cos(), center.y + 9.2 * angle.sin());
            let fill = (level * 4.0 - i as f64).clamp(0.0, 1.0);
            let color = ink.colorWithAlphaComponent(0.24 + 0.76 * fill);
            let path = NSBezierPath::bezierPathWithOvalInRect(NSRect::new(
                NSPoint::new(p.x - 1.0, p.y - 1.0),
                NSSize::new(2.0, 2.0),
            ));
            color.setFill();
            path.fill();
        }

        // CPU and memory bars on the right, with load thresholds.
        for (i, level) in [iv.cpu.get(), iv.memory.get()].into_iter().enumerate() {
            let x = 22.0 + i as f64 * 5.0;
            filled(
                NSRect::new(NSPoint::new(x, 4.0), NSSize::new(4.0, 16.0)),
                &track,
            );
            let level = level.clamp(0.0, 1.0);
            if level > 0.0 {
                let color = if level >= 0.9 {
                    NSColor::systemRedColor()
                } else if level >= 0.75 {
                    NSColor::systemOrangeColor()
                } else {
                    ink.clone()
                };
                let h = (level * 16.0).max(2.0);
                filled(
                    NSRect::new(NSPoint::new(x, 4.0), NSSize::new(4.0, h)),
                    &color,
                );
            }
        }
    }
}
pub const KIND_CPU: u8 = 0;
pub const KIND_MEMORY: u8 = 1;
pub const KIND_NETWORK: u8 = 2;
pub const KIND_DISK: u8 = 3;
pub const KIND_BATTERY: u8 = 4;
pub const KINDS: [u8; 5] = [KIND_CPU, KIND_MEMORY, KIND_NETWORK, KIND_DISK, KIND_BATTERY];
/// The single compact status item; not part of `KINDS`.
pub const KIND_COMPACT: u8 = 5;
const OVERVIEW_H: f64 = 364.0;

pub struct OverviewRow {
    pub title: String,
    pub value: String,
    pub detail: String,
}

#[derive(Default)]
pub struct OverviewData {
    pub rows: Vec<OverviewRow>,
    pub cpu: f64,
    pub memory: f64,
    pub battery: f64,
    pub network: f64,
    pub powered: bool,
    pub tooltip: String,
}

fn rg(x: f64, top: f64, w: f64, h: f64, height: f64) -> objc2_foundation::NSRect {
    objc2_foundation::NSRect::new(
        objc2_foundation::NSPoint::new(x, height - top - h),
        objc2_foundation::NSSize::new(w, h),
    )
}

#[derive(Default)]
pub struct GenericData {
    pub title: String,
    pub big: String,
    pub subtitle: String,
    pub rows: Vec<(String, String)>,
    /// Per-core busy percentages for the CPU panel; empty for other kinds.
    pub cores: Vec<f64>,
}

fn r(x: f64, top: f64, w: f64, h: f64) -> objc2_foundation::NSRect {
    objc2_foundation::NSRect::new(
        objc2_foundation::NSPoint::new(x, H - top - h),
        objc2_foundation::NSSize::new(w, h),
    )
}
fn rgb(c: (u8, u8, u8)) -> Retained<objc2_app_kit::NSColor> {
    objc2_app_kit::NSColor::colorWithSRGBRed_green_blue_alpha(
        c.0 as f64 / 255.0,
        c.1 as f64 / 255.0,
        c.2 as f64 / 255.0,
        1.0,
    )
}

fn cast<T: objc2::Message>(o: Retained<objc2::runtime::AnyObject>) -> Retained<T> {
    unsafe { Retained::from_raw(Retained::into_raw(o).cast()) }.expect("appkit cast")
}
fn init_frame(
    class: &objc2::runtime::AnyClass,
    rect: objc2_foundation::NSRect,
) -> Retained<objc2::runtime::AnyObject> {
    let a: objc2::rc::Allocated<objc2::runtime::AnyObject> =
        unsafe { objc2::msg_send![class, alloc] };
    let r: Option<Retained<objc2::runtime::AnyObject>> =
        unsafe { objc2::msg_send![a, initWithFrame: rect] };
    r.expect("initWithFrame")
}

fn alloc_obj<T: objc2::Message>(class: &objc2::runtime::AnyClass) -> Retained<T> {
    let a: objc2::rc::Allocated<objc2::runtime::AnyObject> =
        unsafe { objc2::msg_send![class, alloc] };
    let r: Option<Retained<objc2::runtime::AnyObject>> = unsafe { objc2::msg_send![a, init] };
    cast(r.expect("alloc init"))
}
fn menu_item(
    title: &str,
    action: objc2::runtime::Sel,
    target: &objc2::runtime::AnyObject,
) -> Retained<objc2_app_kit::NSMenuItem> {
    let a: objc2::rc::Allocated<objc2::runtime::AnyObject> = unsafe {
        objc2::msg_send![
            objc2::runtime::AnyClass::get(c"NSMenuItem").expect("NSMenuItem class"),
            alloc
        ]
    };
    let r: Option<Retained<objc2::runtime::AnyObject>> = unsafe {
        objc2::msg_send![a, initWithTitle: &*objc2_foundation::NSString::from_str(title), action: action, keyEquivalent: &*objc2_foundation::NSString::from_str("")]
    };
    let item: Retained<objc2_app_kit::NSMenuItem> = cast(r.expect("menu item"));
    let _: () = unsafe { objc2::msg_send![&*item, setTarget: target] };
    item
}
fn paint(v: &objc2_app_kit::NSView, c: (u8, u8, u8), radius: f64) {
    v.setWantsLayer(true);
    if let Some(l) = v.layer() {
        let cg = rgb(c).CGColor();
        let ptr = Retained::as_ptr(&cg).cast::<std::ffi::c_void>();
        let _: () = unsafe { objc2::msg_send![&*l, setBackgroundColor: ptr] };
        let _: () = unsafe { objc2::msg_send![&*l, setCornerRadius: radius] };
        let _: () = unsafe { objc2::msg_send![&*l, setMasksToBounds: radius > 0.0] };
    }
}
fn paint_ns(v: &objc2_app_kit::NSView, c: &objc2_app_kit::NSColor, radius: f64) {
    use objc2::rc::Retained;
    v.setWantsLayer(true);
    if let Some(l) = v.layer() {
        let cg = c.CGColor();
        let ptr = Retained::as_ptr(&cg).cast::<std::ffi::c_void>();
        let _: () = unsafe { objc2::msg_send![&*l, setBackgroundColor: ptr] };
        let _: () = unsafe { objc2::msg_send![&*l, setCornerRadius: radius] };
        let _: () = unsafe { objc2::msg_send![&*l, setMasksToBounds: radius > 0.0] };
    }
}
struct Row {
    icon: Retained<objc2_app_kit::NSImageView>,
    name: Retained<objc2_app_kit::NSTextField>,
    value: Retained<objc2_app_kit::NSTextField>,
}
struct Panel {
    view: Retained<objc2_app_kit::NSView>,
    used: Retained<objc2_app_kit::NSTextField>,
    subtitle: Retained<objc2_app_kit::NSTextField>,
    badge: Retained<objc2_app_kit::NSTextField>,
    segs: Vec<Retained<objc2_app_kit::NSView>>,
    legend: Vec<Retained<objc2_app_kit::NSTextField>>,
    dots: Retained<objc2_app_kit::NSImageView>,
    pressure: Retained<objc2_app_kit::NSTextField>,
    swap: Retained<objc2_app_kit::NSTextField>,
    pageout: Retained<objc2_app_kit::NSTextField>,
    top: Vec<Row>,
    footer_sep: Retained<objc2_app_kit::NSView>,
    open: Retained<objc2_app_kit::NSButton>,
    quit: Retained<objc2_app_kit::NSButton>,
}
fn label(
    parent: &objc2_app_kit::NSView,
    text: &str,
    rect: objc2_foundation::NSRect,
    size: f64,
    bold: bool,
    color: &objc2_app_kit::NSColor,
    align: objc2_app_kit::NSTextAlignment,
) -> Retained<objc2_app_kit::NSTextField> {
    use objc2_app_kit::{NSFont, NSTextField};
    use objc2_foundation::NSString;
    let _mtm = MainThreadMarker::new().expect("UI on main thread");
    let f: Retained<NSTextField> = cast(init_frame(objc2::class!(NSTextField), rect));
    f.setStringValue(&NSString::from_str(text));
    let font = if bold {
        NSFont::systemFontOfSize_weight(size, unsafe { objc2_app_kit::NSFontWeightBold })
    } else {
        NSFont::systemFontOfSize(size)
    };
    f.setFont(Some(&font));
    f.setTextColor(Some(color));
    f.setAlignment(align);
    f.setBordered(false);
    f.setDrawsBackground(false);
    f.setEditable(false);
    f.setSelectable(false);
    parent.addSubview(&f);
    f
}
/// Tabular digits keep values from shifting horizontally as they update.
fn digits(f: &objc2_app_kit::NSTextField, size: f64, bold: bool) {
    use objc2_app_kit::{NSFont, NSFontWeightBold, NSFontWeightRegular};
    let weight = if bold {
        unsafe { NSFontWeightBold }
    } else {
        unsafe { NSFontWeightRegular }
    };
    f.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
        size, weight,
    )));
}
pub(crate) const GREEN: (u8, u8, u8) = (52, 199, 89);
pub(crate) const ORANGE: (u8, u8, u8) = (255, 149, 0);
pub(crate) const BLUE: (u8, u8, u8) = (0, 122, 255);
pub(crate) const GRAY: (u8, u8, u8) = (142, 142, 147);
pub(crate) const LIGHT: (u8, u8, u8) = (209, 209, 214);
impl Panel {
    fn new(_mtm: objc2::MainThreadMarker, target: &objc2::runtime::AnyObject) -> Self {
        use objc2_app_kit::{NSButton, NSColor, NSImageView, NSView};
        use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
        let view: Retained<NSView> = cast(init_frame(
            objc2::class!(NSView),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(W, H)),
        ));
        // Header: green chip + title, big used value at right.
        let chip: Retained<NSView> =
            cast(init_frame(objc2::class!(NSView), r(16.0, 16.0, 22.0, 22.0)));
        paint(&chip, GREEN, 7.0);
        view.addSubview(&chip);
        if let Some(sym) = symbol_image("memorychip") {
            let icon: Retained<NSImageView> = cast(init_frame(
                objc2::class!(NSImageView),
                r(19.0, 19.0, 16.0, 16.0),
            ));
            icon.setImage(Some(&sym));
            let tint = NSColor::whiteColor();
            let _: () = unsafe { objc2::msg_send![&*icon, setContentTintColor: &*tint] };
            view.addSubview(&icon);
        }
        label(
            &view,
            "内存",
            r(46.0, 16.0, 120.0, 22.0),
            16.0,
            true,
            &NSColor::labelColor(),
            objc2_app_kit::NSTextAlignment::Left,
        );
        let used = label(
            &view,
            "—",
            r(176.0, 10.0, 138.0, 32.0),
            22.0,
            true,
            &NSColor::labelColor(),
            objc2_app_kit::NSTextAlignment::Right,
        );
        digits(&used, 22.0, true);
        let subtitle = label(
            &view,
            "已使用",
            r(46.0, 40.0, 200.0, 18.0),
            12.5,
            false,
            &NSColor::secondaryLabelColor(),
            objc2_app_kit::NSTextAlignment::Left,
        );
        let badge = label(
            &view,
            "",
            r(248.0, 40.0, 66.0, 18.0),
            11.0,
            true,
            &NSColor::systemGreenColor(),
            objc2_app_kit::NSTextAlignment::Center,
        );
        badge.setDrawsBackground(true);
        badge.setBackgroundColor(Some(
            &NSColor::systemGreenColor().colorWithAlphaComponent(0.16),
        ));
        badge.setWantsLayer(true);
        if let Some(l) = badge.layer() {
            l.setCornerRadius(9.0);
            l.setMasksToBounds(true);
        }
        let seg_colors = [GREEN, ORANGE, BLUE, GRAY, LIGHT];
        let mut segs = Vec::new();
        for (i, c) in seg_colors.iter().enumerate() {
            let s: Retained<NSView> = cast(init_frame(
                objc2::class!(NSView),
                r(16.0 + i as f64 * 59.6, 65.0, 59.6, 10.0),
            ));
            paint(&s, *c, 5.0);
            view.addSubview(&s);
            segs.push(s);
        }
        let mut legend = Vec::new();
        for (i, (name, c)) in ["App 内存", "联动内存", "已压缩", "已缓存", "可用"]
            .into_iter()
            .zip(seg_colors)
            .enumerate()
        {
            let top = 84.0 + i as f64 * 20.0;
            let dot: Retained<NSView> = cast(init_frame(
                objc2::class!(NSView),
                r(18.0, top + 5.0, 8.0, 8.0),
            ));
            paint(&dot, c, 4.0);
            view.addSubview(&dot);
            label(
                &view,
                name,
                r(34.0, top, 140.0, 18.0),
                12.5,
                true,
                &NSColor::labelColor(),
                objc2_app_kit::NSTextAlignment::Left,
            );
            let value = label(
                &view,
                "—",
                r(214.0, top, 100.0, 18.0),
                12.5,
                false,
                &NSColor::labelColor(),
                objc2_app_kit::NSTextAlignment::Right,
            );
            digits(&value, 12.5, false);
            legend.push(value);
        }
        let dots: Retained<NSImageView> = cast(init_frame(
            objc2::class!(NSImageView),
            r(16.0, 188.0, 298.0, 34.0),
        ));
        view.addSubview(&dots);
        let caps = ["内存压力", "交换", "页面换出"];
        let mut stats = Vec::new();
        for (i, cap) in caps.iter().enumerate() {
            let x = 16.0 + i as f64 * 100.0;
            label(
                &view,
                cap,
                r(x, 230.0, 96.0, 15.0),
                11.0,
                false,
                &NSColor::secondaryLabelColor(),
                objc2_app_kit::NSTextAlignment::Left,
            );
            let value = label(
                &view,
                "—",
                r(x, 246.0, 96.0, 19.0),
                14.0,
                true,
                &NSColor::labelColor(),
                objc2_app_kit::NSTextAlignment::Left,
            );
            digits(&value, 14.0, true);
            stats.push(value);
        }
        let mut stats = stats.into_iter();
        let (pressure, swap, pageout) = (
            stats.next().unwrap(),
            stats.next().unwrap(),
            stats.next().unwrap(),
        );
        let sep: Retained<NSView> = cast(init_frame(
            objc2::class!(NSView),
            r(16.0, 276.0, 298.0, 1.0),
        ));
        paint_ns(&sep, &NSColor::separatorColor(), 0.0);
        view.addSubview(&sep);
        label(
            &view,
            "进程",
            r(16.0, 286.0, 120.0, 18.0),
            12.5,
            true,
            &NSColor::labelColor(),
            objc2_app_kit::NSTextAlignment::Left,
        );
        let mut top = Vec::new();
        for i in 0..5 {
            let y = 310.0 + i as f64 * 26.0;
            let icon: Retained<NSImageView> = cast(init_frame(
                objc2::class!(NSImageView),
                r(16.0, y + 1.0, 18.0, 18.0),
            ));
            view.addSubview(&icon);
            let name = label(
                &view,
                "",
                r(42.0, y, 190.0, 20.0),
                13.0,
                false,
                &NSColor::labelColor(),
                objc2_app_kit::NSTextAlignment::Left,
            );
            name.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
            let value = label(
                &view,
                "",
                r(232.0, y, 82.0, 20.0),
                13.0,
                false,
                &NSColor::labelColor(),
                objc2_app_kit::NSTextAlignment::Right,
            );
            digits(&value, 13.0, false);
            top.push(Row { icon, name, value });
        }
        let bsep: Retained<NSView> = cast(init_frame(
            objc2::class!(NSView),
            r(16.0, 440.0, 298.0, 1.0),
        ));
        paint_ns(&bsep, &NSColor::separatorColor(), 0.0);
        view.addSubview(&bsep);
        let open: Retained<NSButton> = cast(init_frame(
            objc2::class!(NSButton),
            r(16.0, 446.0, 145.0, 30.0),
        ));
        open.setTitle(&NSString::from_str("打开 Lull"));
        open.setBezelStyle(objc2_app_kit::NSBezelStyle(1));
        open.setKeyEquivalent(&NSString::from_str("\r"));
        let _: () = unsafe { objc2::msg_send![&*open, setTarget: target] };
        let _: () = unsafe { objc2::msg_send![&*open, setAction: objc2::sel!(openDashboard:)] };
        view.addSubview(&open);
        let quit: Retained<NSButton> = cast(init_frame(
            objc2::class!(NSButton),
            r(169.0, 446.0, 145.0, 30.0),
        ));
        quit.setTitle(&NSString::from_str("退出"));
        quit.setBezelStyle(objc2_app_kit::NSBezelStyle(1));
        let _: () = unsafe { objc2::msg_send![&*quit, setTarget: target] };
        let _: () = unsafe { objc2::msg_send![&*quit, setAction: objc2::sel!(quitApp:)] };
        view.addSubview(&quit);
        Self {
            view,
            used,
            subtitle,
            badge,
            segs,
            legend,
            dots,
            pressure,
            swap,
            pageout,
            top,
            footer_sep: bsep,
            open,
            quit,
        }
    }

    fn set_footer_visible(&self, visible: bool) {
        self.footer_sep.setHidden(!visible);
        self.open.setHidden(!visible);
        self.quit.setHidden(!visible);
    }

    fn apply(&self, d: &PanelData) {
        use objc2_foundation::NSString;
        let set =
            |f: &objc2_app_kit::NSTextField, s: &str| f.setStringValue(&NSString::from_str(s));
        set(&self.used, &d.used_text);
        set(&self.subtitle, &format!("已使用，共 {}", d.total_text));
        set(&self.badge, &d.badge);
        let total: u64 = d.segments.iter().map(|s| s.1).sum();
        let mut x = 16.0;
        for (view, seg) in self.segs.iter().zip(d.segments.iter()) {
            let w = if total > 0 {
                seg.1 as f64 / total as f64 * 298.0
            } else {
                0.0
            };
            view.setFrame(r(x, 65.0, w.max(0.0), 10.0));
            x += w;
        }
        for (f, seg) in self.legend.iter().zip(d.segments.iter()) {
            set(f, &seg.0);
        }
        if let Some(img) = dots_image(&d.history) {
            self.dots.setImage(Some(&img));
        }
        set(&self.pressure, &d.pressure_text);
        set(&self.swap, &d.swap_text);
        set(&self.pageout, &d.pageout_text);
        for (row, top) in self.top.iter().zip(d.top.iter()) {
            set(&row.name, &top.name);
            set(&row.value, &top.size_text);
            row.icon.setImage(top.icon.as_deref());
            row.icon.setHidden(false);
        }
    }
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> *mut std::ffi::c_void;
    fn CGColorSpaceRelease(space: *mut std::ffi::c_void);
    fn CGBitmapContextCreate(
        data: *mut std::ffi::c_void,
        width: usize,
        height: usize,
        bits: usize,
        bytes_per_row: usize,
        space: *mut std::ffi::c_void,
        info: u32,
    ) -> *mut std::ffi::c_void;
    fn CGBitmapContextCreateImage(ctx: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn CGContextRelease(ctx: *mut std::ffi::c_void);
    fn CGImageRelease(img: *mut std::ffi::c_void);
}
fn dots_image(cols: &[(f64, f64, f64)]) -> Option<Retained<objc2_app_kit::NSImage>> {
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSSize;
    if cols.is_empty() {
        return None;
    }
    const W2: usize = 596;
    const H2: usize = 68;
    let mut buf = vec![0u8; W2 * H2 * 4];
    let slot = W2 as f64 / 56.0;
    let put = |buf: &mut Vec<u8>, cx: f64, cy: f64, rad: f64, c: (u8, u8, u8)| {
        let (x0, x1) = ((cx - rad) as i64, (cx + rad) as i64);
        let (y0, y1) = ((cy - rad) as i64, (cy + rad) as i64);
        for y in y0..=y1 {
            for x in x0..=x1 {
                if (x as f64 - cx).powi(2) + (y as f64 - cy).powi(2) <= rad * rad
                    && x >= 0
                    && y >= 0
                    && (x as usize) < W2
                    && (y as usize) < H2
                {
                    let i = (y as usize * W2 + x as usize) * 4;
                    buf[i] = c.0;
                    buf[i + 1] = c.1;
                    buf[i + 2] = c.2;
                    buf[i + 3] = 255;
                }
            }
        }
    };
    for (i, (a, w, c)) in cols.iter().enumerate() {
        let total = a + w + c;
        if total <= 0.0 {
            continue;
        }
        let cx = (i as f64 + 0.5) * slot;
        let base = 62.0;
        let mut y = base;
        for (frac, col) in [(c / total, BLUE), (w / total, ORANGE), (a / total, GREEN)] {
            let hh = frac * 46.0;
            if hh > 1.0 {
                put(&mut buf, cx, y - hh / 2.0, 3.0, col);
            }
            y -= hh;
        }
    }
    let (_space, ctx) = unsafe {
        let s = CGColorSpaceCreateDeviceRGB();
        if s.is_null() {
            return None;
        }
        let cctx = CGBitmapContextCreate(buf.as_mut_ptr().cast(), W2, H2, 8, W2 * 4, s, 0x4000 | 1);
        CGColorSpaceRelease(s);
        (s, cctx)
    };
    if ctx.is_null() {
        return None;
    }
    let cg = unsafe { CGBitmapContextCreateImage(ctx) };
    unsafe { CGContextRelease(ctx) };
    if cg.is_null() {
        return None;
    }
    let alloc: Allocated<AnyObject> = unsafe { msg_send![class!(NSImage), alloc] };
    let img: Option<Retained<AnyObject>> =
        unsafe { msg_send![alloc, initWithCGImage: cg, size: NSSize::new(298.0, 34.0)] };
    unsafe { CGImageRelease(cg) };
    let img = img?;
    Some(unsafe { Retained::from_raw(Retained::into_raw(img).cast()) }.expect("NSImage"))
}
const GH: f64 = 300.0;

struct CoreIvars {
    values: RefCell<Vec<f64>>,
}
impl Default for CoreIvars {
    fn default() -> Self {
        Self {
            values: RefCell::new(Vec::new()),
        }
    }
}

objc2::define_class!(
    #[unsafe(super(objc2_app_kit::NSView))]
    #[name = "LullCoreView"]
    #[ivars = CoreIvars]
    struct CoreView;
    impl CoreView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _rect: objc2_foundation::NSRect) {
            self.paint();
        }
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            self.setNeedsDisplay(true);
        }
    }
);

impl CoreView {
    fn new(mtm: objc2::MainThreadMarker, frame: objc2_foundation::NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(CoreIvars::default());
        unsafe { objc2::msg_send![super(this), initWithFrame: frame] }
    }

    fn set_values(&self, values: Vec<f64>) {
        *self.ivars().values.borrow_mut() = values;
        self.setNeedsDisplay(true);
    }

    fn paint(&self) {
        use objc2_app_kit::{NSBezierPath, NSColor};
        use objc2_foundation::{NSPoint, NSRect, NSSize};
        let values = self.ivars().values.borrow();
        if values.is_empty() {
            return;
        }
        let bounds = self.bounds();
        let n = values.len();
        let gap = 4.0;
        let width = ((bounds.size.width - gap * (n.saturating_sub(1)) as f64) / n as f64).max(1.0);
        let track = NSColor::labelColor().colorWithAlphaComponent(0.16);
        for (i, load) in values.iter().enumerate() {
            let x = i as f64 * (width + gap);
            let frame = NSRect::new(NSPoint::new(x, 0.0), NSSize::new(width, bounds.size.height));
            let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(frame, 2.0, 2.0);
            track.setFill();
            path.fill();
            let fraction = (load / 100.0).clamp(0.0, 1.0);
            if fraction > 0.0 {
                let height = (bounds.size.height * fraction).max(2.0);
                let color = if *load >= 90.0 {
                    NSColor::systemRedColor()
                } else if *load >= 75.0 {
                    NSColor::systemOrangeColor()
                } else {
                    NSColor::systemBlueColor()
                };
                let fill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                    NSRect::new(NSPoint::new(x, 0.0), NSSize::new(width, height)),
                    2.0,
                    2.0,
                );
                color.setFill();
                fill.fill();
            }
        }
    }
}

struct GenericPanel {
    view: Retained<objc2_app_kit::NSView>,
    title: Retained<objc2_app_kit::NSTextField>,
    big: Retained<objc2_app_kit::NSTextField>,
    subtitle: Retained<objc2_app_kit::NSTextField>,
    rows: Vec<(
        Retained<objc2_app_kit::NSTextField>,
        Retained<objc2_app_kit::NSTextField>,
    )>,
    core_label: Retained<objc2_app_kit::NSTextField>,
    cores: Retained<CoreView>,
    open: Retained<objc2_app_kit::NSButton>,
    quit: Retained<objc2_app_kit::NSButton>,
}

impl GenericPanel {
    fn new(
        _mtm: objc2::MainThreadMarker,
        target: &objc2::runtime::AnyObject,
        color: (u8, u8, u8),
        symbol: &str,
    ) -> Self {
        use objc2_app_kit::{NSButton, NSColor, NSImageView, NSView};
        use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
        let view: Retained<NSView> = cast(init_frame(
            objc2::class!(NSView),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(W, GH)),
        ));
        let chip: Retained<NSView> = cast(init_frame(
            objc2::class!(NSView),
            rg(16.0, 14.0, 26.0, 26.0, GH),
        ));
        paint(&chip, color, 7.0);
        view.addSubview(&chip);
        if let Some(sym) = symbol_image(symbol) {
            let icon: Retained<NSImageView> = cast(init_frame(
                objc2::class!(NSImageView),
                rg(21.0, 19.0, 16.0, 16.0, GH),
            ));
            icon.setImage(Some(&sym));
            let tint = NSColor::whiteColor();
            let _: () = unsafe { objc2::msg_send![&*icon, setContentTintColor: &*tint] };
            view.addSubview(&icon);
        }
        let title = label(
            &view,
            "",
            rg(52.0, 16.0, 140.0, 22.0, GH),
            15.0,
            true,
            &NSColor::labelColor(),
            objc2_app_kit::NSTextAlignment::Left,
        );
        let big = label(
            &view,
            "",
            rg(190.0, 12.0, 124.0, 28.0, GH),
            20.0,
            true,
            &NSColor::labelColor(),
            objc2_app_kit::NSTextAlignment::Right,
        );
        digits(&big, 20.0, true);
        let subtitle = label(
            &view,
            "",
            rg(52.0, 48.0, 262.0, 18.0, GH),
            12.0,
            false,
            &NSColor::secondaryLabelColor(),
            objc2_app_kit::NSTextAlignment::Left,
        );
        let sep: Retained<NSView> = cast(init_frame(
            objc2::class!(NSView),
            rg(16.0, 74.0, 298.0, 1.0, GH),
        ));
        paint_ns(&sep, &NSColor::separatorColor(), 0.0);
        view.addSubview(&sep);
        let mut rows = Vec::new();
        for i in 0..6 {
            let top = 88.0 + i as f64 * 26.0;
            let l = label(
                &view,
                "",
                rg(16.0, top, 150.0, 20.0, GH),
                13.0,
                false,
                &NSColor::secondaryLabelColor(),
                objc2_app_kit::NSTextAlignment::Left,
            );
            let v = label(
                &view,
                "",
                rg(190.0, top, 124.0, 20.0, GH),
                13.0,
                false,
                &NSColor::labelColor(),
                objc2_app_kit::NSTextAlignment::Right,
            );
            digits(&v, 13.0, false);
            rows.push((l, v));
        }
        let core_label = label(
            &view,
            "核心",
            rg(16.0, 190.0, 60.0, 18.0, GH),
            11.0,
            false,
            &NSColor::secondaryLabelColor(),
            objc2_app_kit::NSTextAlignment::Left,
        );
        core_label.setHidden(true);
        let cores = CoreView::new(_mtm, rg(80.0, 186.0, 218.0, 52.0, GH));
        cores.setHidden(true);
        view.addSubview(&cores);
        let open: Retained<NSButton> = cast(init_frame(
            objc2::class!(NSButton),
            rg(16.0, 262.0, 145.0, 30.0, GH),
        ));
        open.setTitle(&NSString::from_str("打开 Lull"));
        open.setBezelStyle(objc2_app_kit::NSBezelStyle(1));
        open.setKeyEquivalent(&NSString::from_str("\r"));
        let _: () = unsafe { objc2::msg_send![&*open, setTarget: target] };
        let _: () = unsafe { objc2::msg_send![&*open, setAction: objc2::sel!(openDashboard:)] };
        view.addSubview(&open);
        let quit: Retained<NSButton> = cast(init_frame(
            objc2::class!(NSButton),
            rg(169.0, 262.0, 145.0, 30.0, GH),
        ));
        quit.setTitle(&NSString::from_str("退出"));
        quit.setBezelStyle(objc2_app_kit::NSBezelStyle(1));
        let _: () = unsafe { objc2::msg_send![&*quit, setTarget: target] };
        let _: () = unsafe { objc2::msg_send![&*quit, setAction: objc2::sel!(quitApp:)] };
        view.addSubview(&quit);
        Self {
            view,
            title,
            big,
            subtitle,
            rows,
            core_label,
            cores,
            open,
            quit,
        }
    }
    fn set_footer_visible(&self, visible: bool) {
        self.open.setHidden(!visible);
        self.quit.setHidden(!visible);
    }
    fn apply(&self, d: &GenericData) {
        use objc2_foundation::NSString;
        let set =
            |f: &objc2_app_kit::NSTextField, s: &str| f.setStringValue(&NSString::from_str(s));
        set(&self.title, &d.title);
        set(&self.big, &d.big);
        set(&self.subtitle, &d.subtitle);
        for (i, (l, v)) in self.rows.iter().enumerate() {
            match d.rows.get(i) {
                Some((lt, vt)) => {
                    l.setHidden(false);
                    v.setHidden(false);
                    set(l, lt);
                    set(v, vt);
                }
                None => {
                    l.setHidden(true);
                    v.setHidden(true);
                }
            }
        }
        let has_cores = !d.cores.is_empty();
        self.core_label.setHidden(!has_cores);
        self.cores.setHidden(!has_cores);
        if has_cores {
            self.core_label
                .setStringValue(&NSString::from_str(&format!("核心 {}", d.cores.len())));
            self.cores.set_values(d.cores.clone());
        }
    }
}

objc2::define_class!(
    #[unsafe(super(objc2_app_kit::NSButton))]
    #[name = "LullHoverButton"]
    #[ivars = ()]
    struct HoverButton;
    impl HoverButton {
        #[unsafe(method(mouseEntered:))]
        fn entered(&self, _event: &objc2_app_kit::NSEvent) {
            self.hover();
        }
        #[unsafe(method(mouseMoved:))]
        fn moved(&self, _event: &objc2_app_kit::NSEvent) {
            self.hover();
        }
    }
);

impl HoverButton {
    fn new(mtm: objc2::MainThreadMarker, frame: objc2_foundation::NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { objc2::msg_send![super(this), initWithFrame: frame] }
    }

    fn hover(&self) {
        if let Some(target) = self.target() {
            let _: () = unsafe { objc2::msg_send![&*target, hoverDetail: self] };
        }
    }
}

struct OverviewRowView {
    title: Retained<objc2_app_kit::NSTextField>,
    value: Retained<objc2_app_kit::NSTextField>,
    detail: Retained<objc2_app_kit::NSTextField>,
    hit: Retained<HoverButton>,
}

struct OverviewPanel {
    view: Retained<objc2_app_kit::NSView>,
    rows: Vec<OverviewRowView>,
}

impl OverviewPanel {
    fn new(_mtm: objc2::MainThreadMarker, target: &objc2::runtime::AnyObject) -> Self {
        use objc2_app_kit::{NSButton, NSColor, NSImageView, NSView};
        use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
        let view: Retained<NSView> = cast(init_frame(
            objc2::class!(NSView),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(W, OVERVIEW_H)),
        ));
        let chip: Retained<NSView> = cast(init_frame(
            objc2::class!(NSView),
            rg(16.0, 14.0, 26.0, 26.0, OVERVIEW_H),
        ));
        paint(&chip, (10, 132, 255), 7.0);
        view.addSubview(&chip);
        if let Some(sym) = symbol_image("waveform") {
            let icon: Retained<NSImageView> = cast(init_frame(
                objc2::class!(NSImageView),
                rg(21.0, 19.0, 16.0, 16.0, OVERVIEW_H),
            ));
            icon.setImage(Some(&sym));
            let tint = NSColor::whiteColor();
            let _: () = unsafe { objc2::msg_send![&*icon, setContentTintColor: &*tint] };
            view.addSubview(&icon);
        }
        label(
            &view,
            "Lull",
            rg(52.0, 16.0, 200.0, 22.0, OVERVIEW_H),
            15.0,
            true,
            &NSColor::labelColor(),
            objc2_app_kit::NSTextAlignment::Left,
        );
        label(
            &view,
            "概览 · 点击任一行查看详情",
            rg(52.0, 48.0, 262.0, 18.0, OVERVIEW_H),
            12.0,
            false,
            &NSColor::secondaryLabelColor(),
            objc2_app_kit::NSTextAlignment::Left,
        );
        let sep: Retained<NSView> = cast(init_frame(
            objc2::class!(NSView),
            rg(16.0, 74.0, 298.0, 1.0, OVERVIEW_H),
        ));
        paint_ns(&sep, &NSColor::separatorColor(), 0.0);
        view.addSubview(&sep);

        let mut rows = Vec::new();
        for (i, kind) in [KIND_CPU, KIND_MEMORY, KIND_NETWORK, KIND_DISK, KIND_BATTERY]
            .into_iter()
            .enumerate()
        {
            let top = 88.0 + i as f64 * 44.0;
            let (symbol, color) = match kind {
                KIND_CPU => ("cpu", (10, 132, 255)),
                KIND_MEMORY => ("memorychip", GREEN),
                KIND_NETWORK => ("network", (0, 170, 160)),
                KIND_DISK => ("externaldrive", ORANGE),
                _ => ("battery.100", GREEN),
            };
            if let Some(sym) = symbol_image(symbol) {
                let icon: Retained<NSImageView> = cast(init_frame(
                    objc2::class!(NSImageView),
                    rg(16.0, top + 12.0, 18.0, 18.0, OVERVIEW_H),
                ));
                icon.setImage(Some(&sym));
                let tint = rgb(color);
                let _: () = unsafe { objc2::msg_send![&*icon, setContentTintColor: &*tint] };
                view.addSubview(&icon);
            }
            let name = match kind {
                KIND_CPU => "CPU",
                KIND_MEMORY => "内存",
                KIND_NETWORK => "网络",
                KIND_DISK => "磁盘",
                _ => "电池",
            };
            let title = label(
                &view,
                name,
                rg(44.0, top + 5.0, 130.0, 18.0, OVERVIEW_H),
                13.0,
                true,
                &NSColor::labelColor(),
                objc2_app_kit::NSTextAlignment::Left,
            );
            let detail = label(
                &view,
                "",
                rg(44.0, top + 24.0, 190.0, 15.0, OVERVIEW_H),
                11.5,
                false,
                &NSColor::secondaryLabelColor(),
                objc2_app_kit::NSTextAlignment::Left,
            );
            let value = label(
                &view,
                "—",
                rg(180.0, top + 5.0, 116.0, 18.0, OVERVIEW_H),
                13.0,
                false,
                &NSColor::labelColor(),
                objc2_app_kit::NSTextAlignment::Right,
            );
            digits(&value, 13.0, false);
            if let Some(sym) = symbol_image("chevron.right") {
                let chevron: Retained<NSImageView> = cast(init_frame(
                    objc2::class!(NSImageView),
                    rg(302.0, top + 15.0, 7.0, 10.0, OVERVIEW_H),
                ));
                chevron.setImage(Some(&sym));
                let tint = NSColor::tertiaryLabelColor();
                let _: () = unsafe { objc2::msg_send![&*chevron, setContentTintColor: &*tint] };
                view.addSubview(&chevron);
            }
            if i < 4 {
                let line: Retained<NSView> = cast(init_frame(
                    objc2::class!(NSView),
                    rg(44.0, top + 42.0, 270.0, 1.0, OVERVIEW_H),
                ));
                paint_ns(&line, &NSColor::separatorColor(), 0.0);
                view.addSubview(&line);
            }
            // Transparent overlay so the whole row is the click target.
            let hit = HoverButton::new(_mtm, rg(12.0, top - 2.0, 306.0, 42.0, OVERVIEW_H));
            hit.setTitle(&NSString::from_str(""));
            hit.setBordered(false);
            let _: () = unsafe { objc2::msg_send![&*hit, setTarget: target] };
            let _: () = unsafe { objc2::msg_send![&*hit, setAction: objc2::sel!(hoverDetail:)] };
            let _: () = unsafe { objc2::msg_send![&*hit, setTag: kind as isize] };
            view.addSubview(&hit);
            let area = unsafe {
                objc2_app_kit::NSTrackingArea::initWithRect_options_owner_userInfo(
                    objc2_app_kit::NSTrackingArea::alloc(),
                    hit.bounds(),
                    objc2_app_kit::NSTrackingAreaOptions::MouseEnteredAndExited
                        | objc2_app_kit::NSTrackingAreaOptions::MouseMoved
                        | objc2_app_kit::NSTrackingAreaOptions::ActiveAlways
                        | objc2_app_kit::NSTrackingAreaOptions::InVisibleRect,
                    Some(&hit),
                    None,
                )
            };
            hit.addTrackingArea(&area);
            rows.push(OverviewRowView {
                title,
                value,
                detail,
                hit,
            });
        }

        let bsep: Retained<NSView> = cast(init_frame(
            objc2::class!(NSView),
            rg(16.0, 316.0, 298.0, 1.0, OVERVIEW_H),
        ));
        paint_ns(&bsep, &NSColor::separatorColor(), 0.0);
        view.addSubview(&bsep);
        let open: Retained<NSButton> = cast(init_frame(
            objc2::class!(NSButton),
            rg(16.0, 326.0, 145.0, 30.0, OVERVIEW_H),
        ));
        open.setTitle(&NSString::from_str("打开 Lull"));
        open.setBezelStyle(objc2_app_kit::NSBezelStyle(1));
        open.setKeyEquivalent(&NSString::from_str("\r"));
        let _: () = unsafe { objc2::msg_send![&*open, setTarget: target] };
        let _: () = unsafe { objc2::msg_send![&*open, setAction: objc2::sel!(openDashboard:)] };
        view.addSubview(&open);
        let quit: Retained<NSButton> = cast(init_frame(
            objc2::class!(NSButton),
            rg(169.0, 326.0, 145.0, 30.0, OVERVIEW_H),
        ));
        quit.setTitle(&NSString::from_str("退出"));
        quit.setBezelStyle(objc2_app_kit::NSBezelStyle(1));
        let _: () = unsafe { objc2::msg_send![&*quit, setTarget: target] };
        let _: () = unsafe { objc2::msg_send![&*quit, setAction: objc2::sel!(quitApp:)] };
        view.addSubview(&quit);
        Self { view, rows }
    }

    fn apply(&self, d: &OverviewData) {
        use objc2_foundation::NSString;
        let set =
            |f: &objc2_app_kit::NSTextField, s: &str| f.setStringValue(&NSString::from_str(s));
        for (row, data) in self.rows.iter().zip(d.rows.iter()) {
            set(&row.title, &data.title);
            set(&row.value, &data.value);
            set(&row.detail, &data.detail);
            let label = format!("{} {}，查看详情", data.title, data.value);
            let _: () = unsafe {
                objc2::msg_send![&*row.hit, setAccessibilityLabel: &*NSString::from_str(&label)]
            };
            row.hit.setHidden(false);
        }
        for row in self.rows.iter().skip(d.rows.len()) {
            row.title.setHidden(true);
            row.value.setHidden(true);
            row.detail.setHidden(true);
            row.hit.setHidden(true);
        }
    }
}

struct Slot {
    kind: u8,
    #[allow(dead_code)]
    item: Retained<objc2_app_kit::NSStatusItem>,
    button: Retained<objc2_app_kit::NSStatusBarButton>,
    popover: Retained<objc2_app_kit::NSPopover>,
}

struct ControllerIvars {
    shared: Arc<Shared>,
    slots: Vec<Slot>,
}

pub fn kind_name(kind: u8) -> &'static str {
    match kind {
        KIND_CPU => "CPU",
        KIND_NETWORK => "网络",
        KIND_DISK => "磁盘",
        KIND_BATTERY => "电池",
        KIND_COMPACT => "Lull",
        _ => "内存",
    }
}

fn symbol_image(name: &str) -> Option<Retained<NSImage>> {
    use objc2_foundation::NSString;
    let img: Option<Retained<NSImage>> = unsafe {
        objc2::msg_send![
            objc2::class!(NSImage),
            imageWithSystemSymbolName: &*NSString::from_str(name),
            accessibilityDescription: std::ptr::null::<NSString>()
        ]
    };
    let img = img?;
    let _: () = unsafe { objc2::msg_send![&*img, setTemplate: true] };
    // Normalize every symbol to the same optical height so the five
    // items line up as one set.
    let sz: objc2_foundation::NSSize = unsafe { objc2::msg_send![&*img, size] };
    if sz.height > 0.0 {
        let scale = 16.0 / sz.height;
        let _: () = unsafe {
            objc2::msg_send![&*img, setSize: objc2_foundation::NSSize::new(sz.width * scale, 16.0)]
        };
    }
    Some(img)
}

objc2::define_class!(
    #[unsafe(super(NSObject))]
    #[name = "LullStatusController"]
    #[ivars = ControllerIvars]
    struct StatusController;
    impl StatusController {
        #[unsafe(method(clicked:))]
        fn clicked(&self, sender: &objc2::runtime::AnyObject) {
            let tag: isize = unsafe { objc2::msg_send![sender, tag] };
            let app: Retained<objc2::runtime::AnyObject> = cast(unsafe { objc2::msg_send![objc2::class!(NSApplication), sharedApplication] });
            let ev: Option<Retained<objc2::runtime::AnyObject>> = unsafe { objc2::msg_send![&*app, currentEvent] };
            let right = ev.is_some_and(|e| { let ty: i64 = unsafe { objc2::msg_send![&*e, type] }; let flags: u64 = unsafe { objc2::msg_send![&*e, modifierFlags] }; ty == 3 || flags & (1u64 << 18) != 0 });
            if right { self.show_menu(tag as u8); } else { self.toggle(tag as u8); }
        }
        #[unsafe(method(openDashboard:))]
        fn open_dashboard(&self, _s: &objc2::runtime::AnyObject) {
            self.hide();
            self.ivars().shared.send(StatusEvent::OpenDashboard);
        }
        #[unsafe(method(quitApp:))]
        fn quit_app(&self, _s: &objc2::runtime::AnyObject) {
            self.ivars().shared.send(StatusEvent::Quit);
        }
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &objc2_app_kit::NSEvent) {
            if self
                .ivars()
                .shared
                .compact
                .load(std::sync::atomic::Ordering::Relaxed)
            {
                self.show();
            }
        }
        #[unsafe(method(hoverDetail:))]
        fn hover_detail_action(&self, sender: &objc2::runtime::AnyObject) {
            let tag: isize = unsafe { objc2::msg_send![sender, tag] };
            self.show_side_detail(tag as u8, sender);
        }
        #[unsafe(method(popoverDidClose:))]
        fn did_close(&self, _n: &objc2::runtime::AnyObject) {
            let iv = self.ivars();
            let open = iv.slots.iter().find(|s| {
                let shown: bool = unsafe { objc2::msg_send![&*s.popover, isShown] };
                shown
            }).map(|s| s.kind);
            let compact = iv
                .shared
                .compact
                .load(std::sync::atomic::Ordering::Relaxed);
            let compact_shown = iv.slots.iter().find(|s| s.kind == KIND_COMPACT).is_some_and(|s| {
                unsafe { objc2::msg_send![&*s.popover, isShown] }
            });
            iv.shared.set_open(open);
            if compact && !compact_shown {
                self.hide_details(255);
            }
        }
    }
);

impl StatusController {
    fn slot(&self, kind: u8) -> Option<&Slot> {
        self.ivars().slots.iter().find(|s| s.kind == kind)
    }
    fn toggle(&self, kind: u8) {
        let shown = self.slot(kind).is_some_and(|s| {
            let v: bool = unsafe { objc2::msg_send![&*s.popover, isShown] };
            v
        });
        if shown {
            self.hide();
        } else {
            self.show_slot(kind);
        }
    }
    fn show(&self) {
        let compact = self
            .ivars()
            .shared
            .compact
            .load(std::sync::atomic::Ordering::Relaxed);
        self.show_slot(if compact { KIND_COMPACT } else { KIND_MEMORY });
    }
    fn show_slot(&self, kind: u8) {
        self.hide_others(kind);
        let Some(slot) = self.slot(kind) else { return };
        self.present(kind, &slot.button);
    }
    /// Hovering an overview row shows its detail beside the overview instead
    /// of replacing the overview popover.
    fn show_side_detail(&self, kind: u8, anchor: &objc2::runtime::AnyObject) {
        let iv = self.ivars();
        if !iv.shared.compact.load(std::sync::atomic::Ordering::Relaxed) || !KINDS.contains(&kind) {
            return;
        }
        let overview_shown = self
            .slot(KIND_COMPACT)
            .is_some_and(|s| unsafe { objc2::msg_send![&*s.popover, isShown] });
        if !overview_shown {
            return;
        }
        let Some(slot) = self.slot(kind) else { return };
        let shown: bool = unsafe { objc2::msg_send![&*slot.popover, isShown] };
        if shown && iv.shared.open_kind() == Some(kind) {
            return;
        }
        self.hide_details(kind);
        if !shown {
            let bounds: objc2_foundation::NSRect = unsafe { objc2::msg_send![anchor, bounds] };
            let _: () = unsafe {
                objc2::msg_send![
                    &*slot.popover,
                    showRelativeToRect: bounds,
                    ofView: anchor,
                    preferredEdge: 0_isize
                ]
            };
        }
        let visible: bool = unsafe { objc2::msg_send![&*slot.popover, isShown] };
        if visible {
            iv.shared.set_open(Some(kind));
        }
    }
    fn hide_details(&self, keep: u8) {
        for s in &self.ivars().slots {
            if s.kind == KIND_COMPACT || s.kind == keep {
                continue;
            }
            let shown: bool = unsafe { objc2::msg_send![&*s.popover, isShown] };
            if shown {
                let _: () = unsafe {
                    objc2::msg_send![
                        &*s.popover,
                        performClose: std::ptr::null_mut::<objc2::runtime::AnyObject>()
                    ]
                };
            }
        }
    }
    fn present(&self, kind: u8, anchor: &objc2_app_kit::NSStatusBarButton) {
        let iv = self.ivars();
        let Some(slot) = self.slot(kind) else { return };
        let shown: bool = unsafe { objc2::msg_send![&*slot.popover, isShown] };
        if shown {
            iv.shared.set_open(Some(kind));
            return;
        }
        let _: () = unsafe {
            objc2::msg_send![&*slot.popover, showRelativeToRect: anchor.bounds(), ofView: &**anchor, preferredEdge: 1_isize]
        };
        let shown2: bool = unsafe { objc2::msg_send![&*slot.popover, isShown] };
        if shown2 {
            iv.shared
                .show_retries
                .store(0, std::sync::atomic::Ordering::Relaxed);
            iv.shared.set_open(Some(kind));
        } else if iv
            .shared
            .show_retries
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            < 20
        {
            let shared = iv.shared.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(350));
                shared.wake();
            });
        }
    }
    fn hide_others(&self, keep: u8) {
        let iv = self.ivars();
        for s in &iv.slots {
            if s.kind == keep {
                continue;
            }
            let shown: bool = unsafe { objc2::msg_send![&*s.popover, isShown] };
            if shown {
                let _: () = unsafe {
                    objc2::msg_send![&*s.popover, performClose: std::ptr::null_mut::<objc2::runtime::AnyObject>()]
                };
            }
        }
    }
    fn shown_pub(&self) -> bool {
        self.ivars().slots.iter().any(|s| {
            let v: bool = unsafe { objc2::msg_send![&*s.popover, isShown] };
            v
        })
    }
    fn hide(&self) {
        let iv = self.ivars();
        for s in &iv.slots {
            let shown: bool = unsafe { objc2::msg_send![&*s.popover, isShown] };
            if shown {
                let _: () = unsafe {
                    objc2::msg_send![&*s.popover, performClose: std::ptr::null_mut::<objc2::runtime::AnyObject>()]
                };
            }
        }
        iv.shared.set_open(None);
    }
    fn show_menu(&self, kind: u8) {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSMenu, NSMenuItem};
        let mtm = MainThreadMarker::new().expect("main thread");
        let Some(slot) = self.slot(kind) else { return };
        let me: &objc2::runtime::AnyObject = self;
        let menu: Retained<NSMenu> = alloc_obj(objc2::class!(NSMenu));
        let open = menu_item("打开 Dashboard", objc2::sel!(openDashboard:), me);
        menu.addItem(&open);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let quit = menu_item("退出 Lull", objc2::sel!(quitApp:), me);
        menu.addItem(&quit);
        let _: () = unsafe {
            objc2::msg_send![&*menu, popUpMenuPositioningItem: std::ptr::null_mut::<objc2::runtime::AnyObject>(), atItem: 0_isize, inRect: slot.button.bounds(), ofView: &*slot.button]
        };
    }
}

pub struct Menubar {
    controller: Retained<StatusController>,
    panel: Panel,
    generics: Vec<(u8, GenericPanel)>,
    overview: OverviewPanel,
    compact_view: Retained<CompactView>,
    shared: Arc<Shared>,
    rx: std::sync::mpsc::Receiver<StatusEvent>,
}

impl Menubar {
    pub fn new(waker: cpui::Waker) -> Self {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSStatusBar, NSViewController};
        use objc2_foundation::{NSSize, NSString};
        let mtm = MainThreadMarker::new().expect("menubar must be created on the main thread");
        let (tx, rx) = std::sync::mpsc::channel();
        let shared = Arc::new(Shared::new(tx, waker));
        let bar = NSStatusBar::systemStatusBar();
        let mut slots = Vec::new();
        for kind in KINDS {
            let item = bar.statusItemWithLength(-1.0);
            let button = item.button(mtm).expect("status item button");
            let img = match kind {
                KIND_MEMORY => symbol_image("memorychip")
                    .or_else(|| waveform().and_then(|b| crate::icons::ns_image(&b))),
                KIND_CPU => symbol_image("cpu"),
                KIND_NETWORK => symbol_image("network"),
                KIND_DISK => symbol_image("externaldrive"),
                _ => symbol_image("battery.100"),
            };
            match img {
                Some(img) => {
                    let _: () = unsafe { objc2::msg_send![&*button, setImage: &*img] };
                }
                None => {
                    let _: () = unsafe {
                        objc2::msg_send![&*button, setTitle: &*NSString::from_str(kind_name(kind))]
                    };
                }
            }
            let _: () = unsafe {
                objc2::msg_send![&*button, setToolTip: &*NSString::from_str(kind_name(kind))]
            };
            let _: () = unsafe { objc2::msg_send![&*button, setTag: kind as isize] };
            let popover: Retained<objc2_app_kit::NSPopover> =
                alloc_obj(objc2::runtime::AnyClass::get(c"NSPopover").expect("NSPopover class"));
            let size = if kind == KIND_MEMORY {
                NSSize::new(W, H)
            } else {
                NSSize::new(330.0, GH)
            };
            popover.setContentSize(size);
            popover.setBehavior(objc2_app_kit::NSPopoverBehavior::Transient);
            slots.push(Slot {
                kind,
                item,
                button,
                popover,
            });
        }
        let item = bar.statusItemWithLength(-1.0);
        let button = item.button(mtm).expect("compact status item button");
        let _: () =
            unsafe { objc2::msg_send![&*button, setToolTip: &*NSString::from_str("Lull 概览")] };
        let _: () = unsafe { objc2::msg_send![&*button, setTag: KIND_COMPACT as isize] };
        let popover: Retained<objc2_app_kit::NSPopover> =
            alloc_obj(objc2::runtime::AnyClass::get(c"NSPopover").expect("NSPopover class"));
        popover.setContentSize(NSSize::new(W, OVERVIEW_H));
        popover.setBehavior(objc2_app_kit::NSPopoverBehavior::Transient);
        slots.push(Slot {
            kind: KIND_COMPACT,
            item,
            button,
            popover,
        });
        let alloc = StatusController::alloc().set_ivars(ControllerIvars {
            shared: shared.clone(),
            slots,
        });
        let controller: Retained<StatusController> =
            unsafe { objc2::msg_send![super(alloc), init] };
        let any: &objc2::runtime::AnyObject = &controller;
        for slot in &controller.ivars().slots {
            let _: () = unsafe { objc2::msg_send![&*slot.button, setTarget: any] };
            let _: () =
                unsafe { objc2::msg_send![&*slot.button, setAction: objc2::sel!(clicked:)] };
        }
        let compact_view = CompactView::new(
            mtm,
            objc2_foundation::NSRect::new(
                objc2_foundation::NSPoint::new(0.0, 0.0),
                NSSize::new(COMPACT_W_PT, COMPACT_H_PT),
            ),
        );
        if let Some(slot) = controller.slot(KIND_COMPACT) {
            slot.button.addSubview(&compact_view);
            let _: () = unsafe { objc2::msg_send![&*slot.item, setLength: COMPACT_W_PT] };
            let area = unsafe {
                objc2_app_kit::NSTrackingArea::initWithRect_options_owner_userInfo(
                    objc2_app_kit::NSTrackingArea::alloc(),
                    slot.button.bounds(),
                    objc2_app_kit::NSTrackingAreaOptions::MouseEnteredAndExited
                        | objc2_app_kit::NSTrackingAreaOptions::ActiveAlways
                        | objc2_app_kit::NSTrackingAreaOptions::InVisibleRect,
                    Some(any),
                    None,
                )
            };
            slot.button.addTrackingArea(&area);
        }
        let panel = Panel::new(mtm, any);
        let mut generics: Vec<(u8, GenericPanel)> = Vec::new();
        for kind in KINDS {
            if kind == KIND_MEMORY {
                continue;
            }
            let color = match kind {
                KIND_CPU => (10, 132, 255),
                KIND_NETWORK => (0, 170, 160),
                KIND_DISK => ORANGE,
                _ => GREEN,
            };
            let symbol = match kind {
                KIND_CPU => "cpu",
                KIND_NETWORK => "network",
                KIND_DISK => "externaldrive",
                _ => "battery.100",
            };
            generics.push((kind, GenericPanel::new(mtm, any, color, symbol)));
        }
        let overview = OverviewPanel::new(mtm, any);
        for slot in &controller.ivars().slots {
            let vc: Retained<NSViewController> = alloc_obj(objc2::class!(NSViewController));
            if slot.kind == KIND_COMPACT {
                vc.setView(&overview.view);
            } else if slot.kind == KIND_MEMORY {
                vc.setView(&panel.view);
            } else if let Some((_, gp)) = generics.iter().find(|(k, _)| *k == slot.kind) {
                vc.setView(&gp.view);
            }
            slot.popover.setContentViewController(Some(&vc));
            unsafe {
                let _: () = objc2::msg_send![&*slot.popover, setDelegate: any];
            }
        }
        Self {
            controller,
            panel,
            generics,
            overview,
            compact_view,
            shared,
            rx,
        }
    }
    pub fn visible(&self) -> bool {
        self.shared
            .visible
            .load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn visible_kind(&self) -> Option<u8> {
        self.shared.open_kind()
    }
    pub fn show(&self) {
        self.controller.show();
    }
    pub fn shown(&self) -> bool {
        self.controller.shown_pub()
    }
    /// Show/hide status items and set icon+value layout. Text styles use
    /// variable length so each item follows its current value instead of
    /// reserving fixed empty space.
    pub fn apply_settings(&self, s: &crate::settings::Settings) {
        use objc2_foundation::NSString;
        self.shared
            .compact
            .store(s.compact, std::sync::atomic::Ordering::Relaxed);
        // Compact overview keeps its own footer; side details must not
        // repeat the same two actions beside it.
        self.panel.set_footer_visible(!s.compact);
        for (_, gp) in &self.generics {
            gp.set_footer_visible(!s.compact);
        }
        for slot in &self.controller.ivars().slots {
            if slot.kind == KIND_COMPACT {
                let _: () = unsafe { objc2::msg_send![&*slot.item, setVisible: s.compact] };
                if s.compact {
                    let _: () = unsafe {
                        objc2::msg_send![&*slot.button, setTitle: &*NSString::from_str("")]
                    };
                    let _: () = unsafe { objc2::msg_send![&*slot.item, setLength: COMPACT_W_PT] };
                }
                continue;
            }
            let show = !s.compact && s.visible(slot.kind);
            let _: () = unsafe { objc2::msg_send![&*slot.item, setVisible: show] };
            // NSImageOnly=1 for icon mode, NSImageLeft=2 with a value,
            // NSNoImage=0 for value-only ("17%") and label+value
            // ("CPU 17%") modes.
            let pos: isize = match s.menu_style {
                1 => 2,
                2 | 3 => 0,
                _ => 1,
            };
            let _: () = unsafe { objc2::msg_send![&*slot.button, setImagePosition: pos] };
            if s.menu_style == 0 {
                let _: () =
                    unsafe { objc2::msg_send![&*slot.button, setTitle: &*NSString::from_str("")] };
            }
            // Variable length follows the icon/value width, so text styles
            // do not reserve fixed empty space between items.
            let _: () = unsafe { objc2::msg_send![&*slot.item, setLength: -1.0f64] };
        }
    }

    /// Switches the activation policy: Regular shows a Dock icon while
    /// the Dashboard is open, Accessory hides it again.
    pub fn set_dock_visible(&self, on: bool) {
        let app: Retained<objc2::runtime::AnyObject> =
            cast(unsafe { objc2::msg_send![objc2::class!(NSApplication), sharedApplication] });
        let policy: isize = if on { 0 } else { 1 };
        let _: bool = unsafe { objc2::msg_send![&*app, setActivationPolicy: policy] };
    }

    pub fn apply_titles(&self, titles: &[(u8, String)]) {
        use objc2_app_kit::NSFont;
        use objc2_foundation::NSString;
        let font: Retained<NSFont> = NSFont::monospacedDigitSystemFontOfSize_weight(12.0, unsafe {
            objc2_app_kit::NSFontWeightRegular
        });
        for (kind, text) in titles {
            if let Some(slot) = self
                .controller
                .ivars()
                .slots
                .iter()
                .find(|s| s.kind == *kind)
            {
                let _: bool = unsafe { objc2::msg_send![&*slot.button, setFont: &*font] };
                let _: () = unsafe {
                    objc2::msg_send![&*slot.button, setTitle: &*NSString::from_str(text)]
                };
            }
        }
    }

    pub fn apply(&self, d: &PanelData) {
        self.panel.apply(d);
    }
    pub fn apply_generic(&self, kind: u8, d: &GenericData) {
        if let Some((_, gp)) = self.generics.iter().find(|(k, _)| *k == kind) {
            gp.apply(d);
        }
    }
    pub fn apply_overview(&self, d: &OverviewData) {
        use objc2_foundation::NSString;
        self.overview.apply(d);
        self.compact_view
            .set_levels(d.cpu, d.memory, d.battery, d.network, d.powered);
        if let Some(slot) = self
            .controller
            .ivars()
            .slots
            .iter()
            .find(|s| s.kind == KIND_COMPACT)
            && !d.tooltip.is_empty()
        {
            let _: () = unsafe {
                objc2::msg_send![&*slot.button, setToolTip: &*NSString::from_str(&d.tooltip)]
            };
        }
    }
    pub fn poll(&self) -> Vec<StatusEvent> {
        let mut out = Vec::new();
        while let Ok(e) = self.rx.try_recv() {
            out.push(e);
        }
        out
    }
}

impl Drop for Menubar {
    fn drop(&mut self) {
        let bar = objc2_app_kit::NSStatusBar::systemStatusBar();
        for slot in &self.controller.ivars().slots {
            bar.removeStatusItem(&slot.item);
        }
    }
}
