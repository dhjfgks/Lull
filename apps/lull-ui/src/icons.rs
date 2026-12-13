//! Native icons for process rows.
//!
//! Extraction (`NSWorkspace.iconForFile` + a 32px bitmap draw) costs tens
//! of milliseconds the first time LaunchServices sees a path, so it runs
//! lazily for the rows being drawn, is budgeted per time window, and the
//! result (including "no icon") is cached by path. Non-app executables are
//! left to the UI's built-in symbol fallback instead of a generic file icon.
//! Steady state is one hash lookup per visible row.
use cpui::Bitmap;
use objc2::rc::Retained;
use objc2_app_kit::NSImage;
use std::{
    collections::HashMap,
    path::Path,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

const SIZE: i64 = 32;
const BUDGET_MAX: u32 = 3;
const BUDGET_WINDOW: Duration = Duration::from_millis(50);

fn cache() -> &'static Mutex<HashMap<String, Option<Bitmap>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Bitmap>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn budget() -> &'static Mutex<(Instant, u32)> {
    static BUDGET: OnceLock<Mutex<(Instant, u32)>> = OnceLock::new();
    BUDGET.get_or_init(|| Mutex::new((Instant::now(), 0)))
}

/// The `.app` bundle owning an executable path, if any ancestor directory
/// is one (`.../Google Chrome.app/Contents/MacOS/Google Chrome`).
fn icon_target(exe_path: &str) -> Option<String> {
    for ancestor in Path::new(exe_path).ancestors() {
        let Some(name) = ancestor.file_name().map(|f| f.to_string_lossy()) else {
            continue;
        };
        if let Some(base) = name.strip_suffix(".app.bundle") {
            // Code-signing clone (e.g. Chrome's main process): LaunchServices
            // only resolves a generic icon for the clone, so map it back to

            let home = std::env::var("HOME").unwrap_or_default();
            for dir in [
                "/Applications/".to_string(),
                format!("{home}/Applications/"),
            ] {
                let candidate = format!("{dir}{base}.app");
                if Path::new(&candidate).is_dir() {
                    return Some(candidate);
                }
            }
            return Some(ancestor.to_string_lossy().into_owned());
        }
        if name.ends_with(".app") {
            return Some(ancestor.to_string_lossy().into_owned());
        }
    }
    None
}

/// Icon for the app owning `exe_path`, extracting and caching on first use.
/// Returns `None` for non-app processes and while the per-window extraction
/// budget is spent (the next redraw retries).
pub fn icon_for(exe_path: &str) -> Option<Bitmap> {
    let target = icon_target(exe_path)?;
    if let Some(hit) = cache().lock().unwrap().get(&target) {
        return hit.clone();
    }
    {
        let mut budget = budget().lock().unwrap();
        let now = Instant::now();
        if now.duration_since(budget.0) >= BUDGET_WINDOW {
            *budget = (now, 0);
        }
        if budget.1 >= BUDGET_MAX {
            return None;
        }
        budget.1 += 1;
    }
    let icon = extract(&target);
    cache().lock().unwrap().insert(target, icon.clone());
    icon
}

#[repr(C)]
struct CGPoint {
    x: f64,
    y: f64,
}
#[repr(C)]
struct CGSize {
    width: f64,
    height: f64,
}
#[repr(C)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}
use std::ffi::c_void;
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        w: usize,
        h: usize,
        bpc: usize,
        bpr: usize,
        space: *mut c_void,
        info: u32,
    ) -> *mut c_void;
    fn CGContextDrawImage(ctx: *mut c_void, rect: CGRect, image: *const c_void);
    fn CGContextRelease(ctx: *mut c_void);
}

fn extract(app: &str) -> Option<Bitmap> {
    use objc2_app_kit::{NSImage, NSWorkspace};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

    let path = NSString::from_str(app);
    let image: &NSImage = &NSWorkspace::sharedWorkspace().iconForFile(&path);
    let rect = NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(SIZE as f64, SIZE as f64),
    );
    // Rasterize thread-safely: get a scaled CGImage, draw it into our own
    // CGBitmapContext (premultiplied-last, 32-bit big-endian = RGBA bytes).
    let mut dest = rect;
    let cg = unsafe { image.CGImageForProposedRect_context_hints(&mut dest, None, None) }?;
    let n = SIZE as usize;
    let mut pixels = vec![0u8; n * n * 4];
    let space = unsafe { CGColorSpaceCreateDeviceRGB() };
    if space.is_null() {
        return None;
    }
    let ctx = unsafe {
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            n,
            n,
            8,
            n * 4,
            space,
            0x4000 | 1,
        )
    };
    unsafe { CGColorSpaceRelease(space) };
    if ctx.is_null() {
        return None;
    }
    let cg_rect = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size: CGSize {
            width: SIZE as f64,
            height: SIZE as f64,
        },
    };
    unsafe { CGContextDrawImage(ctx, cg_rect, &*cg as *const _ as *const c_void) };
    unsafe { CGContextRelease(ctx) };
    // Buffer is RGBA premultiplied (ByteOrder32Big|PremultipliedLast);
    // convert to straight alpha.
    for px in pixels.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a != 255 {
            for c in &mut px[..3] {
                *c = ((*c as u16 * 255) / a as u16).min(255) as u8;
            }
        }
    }
    Bitmap::from_rgba(SIZE as u32, SIZE as u32, pixels)
}

/// Converts a bitmap to an `NSImage` sized at half its pixel dimensions
/// (2x retina). Black-only bitmaps become template images.
pub fn ns_image(bitmap: &Bitmap) -> Option<Retained<NSImage>> {
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_app_kit::NSDeviceRGBColorSpace;
    use objc2_foundation::{NSSize, NSString};
    let (w, h) = (bitmap.size().0 as usize, bitmap.size().1 as usize);
    if w == 0 || h == 0 || bitmap.rgba().len() < w * h * 4 {
        return None;
    }
    // SAFETY: AppKit's device RGB colorspace name lives for the process.
    let space: &NSString = unsafe { NSDeviceRGBColorSpace };
    // SAFETY: alloc/init messages on the AppKit classes; the rep owns its
    // plane buffer, copied premultiplied straight through (bitmap rep
    // data is top-down, like our bitmaps; flipping here made icons appear
    // upside down in NSImageView while CPUI rows rendered them correctly).
    let image: Retained<NSImage> = unsafe {
        let rep_alloc: Allocated<AnyObject> = msg_send![class!(NSBitmapImageRep), alloc];
        let rep: Option<Retained<AnyObject>> = msg_send![
            rep_alloc,
            initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
            pixelsWide: w as isize,
            pixelsHigh: h as isize,
            bitsPerSample: 8_isize,
            samplesPerPixel: 4_isize,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: space,
            bytesPerRow: (w * 4) as isize,
            bitsPerPixel: 32_isize
        ];
        let rep = rep?;
        let data: *mut u8 = msg_send![&*rep, bitmapData];
        if data.is_null() {
            return None;
        }
        let src = bitmap.rgba();
        for y in 0..h {
            let srow = &src[y * w * 4..(y + 1) * w * 4];
            let drow = data.add(y * w * 4);
            for (d, s) in data_slice(drow, w * 4)
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(srow.as_chunks::<4>().0)
            {
                let a = s[3] as u16;
                d[0] = ((s[0] as u16 * a) / 255) as u8;
                d[1] = ((s[1] as u16 * a) / 255) as u8;
                d[2] = ((s[2] as u16 * a) / 255) as u8;
                d[3] = s[3];
            }
        }
        let image_alloc: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
        let image: Option<Retained<AnyObject>> = msg_send![image_alloc, init];
        let image = image?;
        let _: () = msg_send![&*image, addRepresentation: &*rep];
        let template = bitmap
            .rgba()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[3] == 0 || p[..3] == [0, 0, 0])
            && bitmap.rgba().as_chunks::<4>().0.iter().any(|p| p[3] != 0);
        let _: () = msg_send![&*image, setTemplate: template];
        let _: () = msg_send![&*image, setSize: NSSize::new(w as f64 / 2.0, h as f64 / 2.0)];
        Retained::from_raw(Retained::into_raw(image).cast::<NSImage>()).expect("valid NSImage")
    };
    Some(image)
}

unsafe fn data_slice<'a>(ptr: *mut u8, len: usize) -> &'a mut [u8] {
    // SAFETY: caller guarantees len writable bytes at ptr.
    unsafe { std::slice::from_raw_parts_mut(ptr, len) }
}
