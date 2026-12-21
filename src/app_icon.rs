//! Значок программы из «Быстрых ссылок»: `tray-remote-control-settings --app-icon <источник> <файл>`.
//! Источник - картинка (ico, png, svg), файл со значками (.exe/.dll/.lnk, `файл,номер`) на Windows,
//! .icns или .app на macOS. Результат - 16x16 RGBA (1024 байта), как у значков сайтов; не вышло - пустой
//! файл, чтобы значок не пытался снова, пока источник не поменяется.

use std::path::Path;

const MAX: u64 = 4 << 20;

pub fn run(src: &str, out: &str) -> i32 {
    if src.is_empty() || out.is_empty() {
        return 2;
    }
    let px = icon(src).filter(|p| p.len() == 16 * 16 * 4).unwrap_or_default();
    match crate::favicon::write_atomic(Path::new(out), &px) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

fn read(path: &Path) -> Option<Vec<u8>> {
    (std::fs::metadata(path).ok()?.len() <= MAX).then(|| std::fs::read(path).ok()).flatten()
}

pub fn icon(src: &str) -> Option<Vec<u8>> {
    // «файл,номер» - значок по номеру из .dll или .exe, как пишет его Windows
    let (src, index) = crate::config::icon_source(src);
    let lower = src.to_ascii_lowercase();
    if lower.ends_with(".svg") {
        return svg(&read(Path::new(src))?);
    }
    if lower.ends_with(".png") || lower.ends_with(".ico") {
        return crate::favicon::decode(&read(Path::new(src))?);
    }
    from_program(src, index)
}

fn svg(data: &[u8]) -> Option<Vec<u8>> {
    let tree = resvg::usvg::Tree::from_data(data, &resvg::usvg::Options::default()).ok()?;
    let size = tree.size();
    let k = 16.0 / size.width().max(size.height());
    let mut pix = resvg::tiny_skia::Pixmap::new(16, 16)?;
    // по центру, с сохранением пропорций
    let (dx, dy) = ((16.0 - size.width() * k) / 2.0, (16.0 - size.height() * k) / 2.0);
    resvg::render(&tree, resvg::tiny_skia::Transform::from_row(k, 0.0, 0.0, k, dx, dy), &mut pix.as_mut());
    // tiny-skia хранит цвет, умноженный на прозрачность; меню ждёт обычный RGBA
    Some(pix.pixels().iter().flat_map(|p| { let c = p.demultiply(); [c.red(), c.green(), c.blue(), c.alpha()] }).collect())
}

#[cfg(windows)]
fn from_program(src: &str, index: Option<i32>) -> Option<Vec<u8>> {
    use windows_sys::Win32::Graphics::Gdi::{DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS};
    use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows_sys::Win32::UI::Shell::{ExtractIconExW, SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};
    // обработчикам значков оболочки нужен COM
    unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    let wide: Vec<u16> = src.encode_utf16().chain([0]).collect();
    let lower = src.to_ascii_lowercase();
    let library = [".dll", ".icl", ".mun", ".cpl"].iter().any(|e| lower.ends_with(e));
    let mut icon = std::ptr::null_mut();
    if index.is_some() || library {
        // значок по номеру из файла-библиотеки значков (без номера - первый)
        unsafe { ExtractIconExW(wide.as_ptr(), index.unwrap_or(0), &mut icon, std::ptr::null_mut(), 1) };
    } else {
        // SHGetFileInfo знает и .exe, и ярлыки .lnk, и значки по типу файла
        let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
        if unsafe { SHGetFileInfoW(wide.as_ptr(), 0, &mut info, std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON) } != 0 {
            icon = info.hIcon;
        }
    }
    if icon.is_null() {
        return None;
    }
    let mut ii: ICONINFO = unsafe { std::mem::zeroed() };
    let got = unsafe { GetIconInfo(icon, &mut ii) } != 0;
    unsafe { DestroyIcon(icon) };
    if !got {
        return None;
    }
    // размер берётся у самого рисунка: при масштабе экрана больше 100% «большой» значок не 32x32
    let mut bm: BITMAP = unsafe { std::mem::zeroed() };
    let sized = !ii.hbmColor.is_null() && unsafe { GetObjectW(ii.hbmColor, std::mem::size_of::<BITMAP>() as i32, (&mut bm as *mut BITMAP).cast()) } != 0;
    let (w, h) = (bm.bmWidth.max(0) as usize, bm.bmHeight.unsigned_abs() as usize);
    if !sized || w == 0 || h == 0 || w > 256 || h > 256 {
        unsafe {
            DeleteObject(ii.hbmColor);
            DeleteObject(ii.hbmMask);
        }
        return None;
    }
    let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bmi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w as i32, biHeight: -(h as i32), biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..unsafe { std::mem::zeroed() } };
    let mut bgra = vec![0u8; w * h * 4];
    let dc = unsafe { GetDC(std::ptr::null_mut()) };
    let lines = unsafe { GetDIBits(dc, ii.hbmColor, 0, h as u32, bgra.as_mut_ptr().cast(), &mut bmi, DIB_RGB_COLORS) };
    unsafe {
        ReleaseDC(std::ptr::null_mut(), dc);
        DeleteObject(ii.hbmColor);
        DeleteObject(ii.hbmMask);
    }
    if lines != h as i32 {
        return None;
    }
    // shortcut: у старых значков без прозрачности альфа нулевая - делаем их непрозрачными целиком,
    // без маски (углы будут квадратными); маску читать, если такие значки начнут попадаться
    let opaque = bgra.chunks(4).all(|p| p[3] == 0);
    let rgba: Vec<u8> = bgra.chunks(4).flat_map(|p| [p[2], p[1], p[0], if opaque { 255 } else { p[3] }]).collect();
    Some(crate::favicon::scale(&rgba, w, h))
}

#[cfg(target_os = "macos")]
fn from_program(src: &str, _index: Option<i32>) -> Option<Vec<u8>> {
    use std::process::Command;
    let app = Path::new(src.trim_end_matches('/'));
    let icns = match app.extension()?.to_str()? {
        "icns" => app.to_path_buf(),
        "app" => {
            // имя файла значка - в Info.plist (CFBundleIconFile), иногда без расширения
            let out = Command::new("defaults").arg("read").arg(app.join("Contents/Info")).arg("CFBundleIconFile").output().ok()?;
            let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let name = if name.is_empty() { "AppIcon".to_string() } else { name };
            app.join("Contents/Resources").join(if name.ends_with(".icns") { name } else { format!("{name}.icns") })
        }
        _ => return None,
    };
    let tmp = std::env::temp_dir().join(format!("trc-app-icon-{}.png", std::process::id()));
    // sips есть в каждой macOS и сам выбирает подходящий размер из .icns
    let ok = Command::new("sips").args(["-s", "format", "png", "-Z", "32"]).arg(&icns).arg("--out").arg(&tmp).output().map(|o| o.status.success()).unwrap_or(false);
    let px = if ok { read(&tmp).and_then(|d| crate::favicon::decode(&d)) } else { None };
    let _ = std::fs::remove_file(&tmp);
    px
}

/// Linux: у программы своего значка нет (он в .desktop и теме значков) - пользователь выбирает картинку.
#[cfg(not(any(windows, target_os = "macos")))]
fn from_program(_src: &str, _index: Option<i32>) -> Option<Vec<u8>> {
    None
}
