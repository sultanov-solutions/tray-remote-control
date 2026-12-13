//! Значок сайта для пункта меню: `tray-remote-control-settings --favicon <порт> <адрес> <файл>`.
//! Страница и картинка берутся системным curl через прокси машины, картинка разбирается здесь и
//! сохраняется как 16x16 RGBA (1024 байта). Значок в трее ничего не разбирает: только читает файл.
//! Всё, что пришло с сайта, недоверенное: размеры проверяются, паники на чужих данных нет.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const N: usize = 16;
const PAGE_MAX: usize = 512 << 10;
const ICON_MAX: usize = 256 << 10;
const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// Точка входа режима `--favicon`. 0 - файл записан (в том числе пустой: значка у сайта нет),
/// 2 - плохие аргументы, 3 - сайт не отвечал совсем (файл не пишется, попробуем позже).
pub fn run(port: &str, url: &str, out: &str) -> i32 {
    let port: u16 = match port.parse() {
        Ok(p) if p > 0 => p,
        _ => return 2,
    };
    if !crate::config::safe_url(url) || out.is_empty() {
        return 2;
    }
    let out = PathBuf::from(out);
    // curl кладёт скачанное во временный файл рядом и сам папку не создаёт: без неё падало всё
    if let Some(dir) = out.parent() {
        if std::fs::create_dir_all(dir).is_err() {
            return 1;
        }
    }
    let tmp = out.with_extension("fetch");
    let mut reached = false;
    let mut base = url.to_string();
    let mut cands = Vec::new();
    // что произошло - в журнал рядом со значком (`<файл>.log`): без него причину глобуса не узнать
    let mut log = Vec::new();
    match fetch(port, url, PAGE_MAX, &tmp, true) {
        Ok((eff, body)) => {
            reached = true;
            if crate::config::safe_url(&eff) {
                base = eff;
            }
            cands = find_icons(&String::from_utf8_lossy(&body), &base);
            log.push(format!("page {url}: ok, {} bytes, icons in page: {}", body.len(), cands.len()));
        }
        Err(e) => log.push(format!("page {url}: {e}")),
    }
    let fallback = format!("{}/favicon.ico", origin(&base));
    if !cands.contains(&fallback) {
        cands.push(fallback);
    }
    let mut pic = None;
    for c in cands.iter().take(4) {
        match fetch(port, c, ICON_MAX, &tmp, false) {
            Ok((_, data)) => {
                reached = true;
                if let Some(p) = decode(&data) {
                    log.push(format!("icon {c}: ok"));
                    pic = Some(p);
                    break;
                }
                let head: String = data.iter().take(8).map(|b| format!("{b:02x}")).collect();
                log.push(format!("icon {c}: {} bytes, not PNG/ICO (starts {head})", data.len()));
            }
            Err(e) => log.push(format!("icon {c}: {e}")),
        }
    }
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::write(out.with_extension("log"), log.join("\n") + "\n");
    if !reached {
        return 3;
    }
    match write_atomic(&out, &pic.unwrap_or_default()) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

pub fn write_atomic(out: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = out.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, out)
}

/// Скачивает адрес через SOCKS-прокси (имена разрешает сервер) в файл `tmp`; возвращает конечный
/// адрес после переходов и не больше `max` байт тела. У страницы (`page`) больше - не ошибка:
/// ссылки на значок стоят в её начале, хвост отбрасывается.
fn fetch(port: u16, url: &str, max: usize, tmp: &Path, page: bool) -> Result<(String, Vec<u8>), String> {
    if !crate::config::safe_url(url) {
        return Err("unsafe address".into());
    }
    let mut cmd = Command::new(crate::update::curl());
    // -k: внутренние сайты часто с самоподписанным сертификатом; от сайта берётся только
    // картинка, ему ничего не отправляется (ни куки, ни данные), поэтому проверка сертификата
    // здесь ничего не защищает
    // страница: на диск не больше 8 МБ (большие главные страницы - обычное дело), читаем начало
    let limit = if page { 8 << 20 } else { max };
    cmd.args(["-q", "-sSfLk", "--globoff", "--max-filesize", &limit.to_string(), "--limit-rate", "4M", "--proto", "=http,https", "--proto-redir", "=http,https", "--max-redirs", "5", "-m", "10"]);
    cmd.arg("--socks5-hostname").arg(format!("127.0.0.1:{port}"));
    cmd.args(["-A", "tray-remote-control-favicon", "-w", "%{url_effective}", "-o"]).arg(tmp).arg(url);
    crate::ssh::quiet(&mut cmd);
    let o = crate::ssh::run_limited(cmd, Duration::from_secs(15), 4096);
    if o.code != 0 {
        return Err(format!("curl exit {}: {}", o.code, crate::ssh::first_line(&o.err)));
    }
    let mut body = Vec::new();
    std::fs::File::open(tmp).and_then(|f| f.take(max as u64 + 1).read_to_end(&mut body)).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(tmp);
    if body.len() > max {
        if !page {
            return Err(format!("more than {max} bytes"));
        }
        body.truncate(max);
    }
    Ok((o.out.trim().to_string(), body))
}

/// `http(s)://хозяин[:порт]` из безопасного адреса.
fn origin(url: &str) -> &str {
    let start = url.find("://").map(|i| i + 3).unwrap_or(0);
    match url[start..].find('/') {
        Some(i) => &url[..start + i],
        None => url,
    }
}

/// Атрибуты тега `<link ...>`: (имя в нижнем регистре, значение).
fn attrs(tag: &str) -> Vec<(String, String)> {
    let b = tag.as_bytes();
    let (mut i, mut out) = (0, Vec::new());
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let s = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'/' {
            i += 1;
        }
        let name = tag[s..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut val = String::new();
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                let s = i + 1;
                i = s;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                val = tag[s..i].to_string();
                i += 1;
            } else {
                let s = i;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                val = tag[s..i].to_string();
            }
        }
        if !name.is_empty() {
            out.push((name, val));
        }
    }
    out
}

/// Адреса значков из страницы по убыванию пригодности (без SVG и data:), готовые для curl.
/// `base` - конечный адрес страницы.
pub fn find_icons(html: &str, base: &str) -> Vec<String> {
    let low = html.to_ascii_lowercase(); // длина и границы символов те же, что у html
    let mut found: Vec<(u8, String)> = Vec::new();
    let mut from = 0;
    while let Some(p) = low[from..].find("<link") {
        let start = from + p + 5;
        from = start;
        let end = match low[start..].find('>') {
            Some(e) if e <= 2000 => start + e,
            _ => continue,
        };
        let a = attrs(&html[start..end]);
        let get = |k: &str| a.iter().find(|(n, _)| n == k).map(|(_, v)| v.to_ascii_lowercase()).unwrap_or_default();
        let Some(href) = a.iter().find(|(n, _)| n == "href").map(|(_, v)| v.trim().replace("&amp;", "&")) else { continue };
        let (rel, typ) = (get("rel"), get("type"));
        let path = href.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
        if !rel.contains("icon") || href.is_empty() || typ.contains("svg") || path.ends_with(".svg") || href.to_ascii_lowercase().starts_with("data:") {
            continue;
        }
        let sizes = get("sizes");
        let score = if rel.contains("apple") {
            2
        } else if sizes.contains("16x16") || sizes.contains("32x32") || sizes.is_empty() && (typ.contains("png") || typ.contains("icon") || path.ends_with(".ico") || path.ends_with(".png")) {
            0
        } else {
            1
        };
        if let Some(u) = resolve(base, href.split('#').next().unwrap_or("")) {
            if !found.iter().any(|(_, f)| *f == u) {
                found.push((score, u));
            }
        }
    }
    found.sort_by_key(|(s, _)| *s); // сортировка устойчива: при равенстве порядок страницы
    found.into_iter().map(|(_, u)| u).collect()
}

/// Абсолютный адрес по `href` страницы `base`; `None`, если он не проходит проверку адресов.
/// Пути вида `../` curl сворачивает сам.
fn resolve(base: &str, href: &str) -> Option<String> {
    let scheme = base.split("://").next()?;
    let u = if href.starts_with("http://") || href.starts_with("https://") {
        href.to_string()
    } else if let Some(r) = href.strip_prefix("//") {
        format!("{scheme}://{r}")
    } else if href.starts_with('/') {
        format!("{}{href}", origin(base))
    } else {
        let no_q = base.split('?').next().unwrap_or(base);
        let dir = match no_q[origin(no_q).len()..].rfind('/') {
            Some(i) => &no_q[..origin(no_q).len() + i + 1],
            None => &format!("{}/", origin(no_q)),
        };
        format!("{dir}{href}")
    };
    crate::config::safe_url(&u).then_some(u)
}

/// Картинка PNG или ICO → 16x16 RGBA (1024 байта); `None`, если разобрать нельзя.
pub fn decode(data: &[u8]) -> Option<Vec<u8>> {
    let (px, w, h) = if data.starts_with(&PNG_SIG) {
        png(data)?
    } else if data.starts_with(&[0, 0, 1, 0]) {
        ico(data)?
    } else {
        return None;
    };
    Some(scale(&px, w, h))
}

fn png(data: &[u8]) -> Option<(Vec<u8>, usize, usize)> {
    let mut d = png::Decoder::new_with_limits(Cursor::new(data), png::Limits { bytes: 8 << 20 });
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = d.read_info().ok()?;
    let (w, h) = (r.info().width as usize, r.info().height as usize);
    if w == 0 || h == 0 || w > 1024 || h > 1024 {
        return None;
    }
    let mut buf = vec![0u8; r.output_buffer_size()?];
    let f = r.next_frame(&mut buf).ok()?;
    let buf = buf.get(..f.buffer_size())?;
    let mut px = Vec::with_capacity(w * h * 4);
    match f.color_type {
        png::ColorType::Rgba => px.extend_from_slice(buf),
        png::ColorType::Rgb => buf.chunks(3).for_each(|c| {
            if let [r, g, b] = *c {
                px.extend_from_slice(&[r, g, b, 255]);
            }
        }),
        png::ColorType::Grayscale => buf.iter().for_each(|&g| px.extend_from_slice(&[g, g, g, 255])),
        png::ColorType::GrayscaleAlpha => buf.chunks(2).for_each(|c| {
            if let [g, a] = *c {
                px.extend_from_slice(&[g, g, g, a]);
            }
        }),
        _ => return None,
    }
    (px.len() == w * h * 4).then_some((px, w, h))
}

fn u16le(d: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(d.get(at..at.checked_add(2)?)?.try_into().ok()?) as usize)
}

fn u32le(d: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32::from_le_bytes(d.get(at..at.checked_add(4)?)?.try_into().ok()?)).ok()
}

fn ico(data: &[u8]) -> Option<(Vec<u8>, usize, usize)> {
    let count = u16le(data, 4)?;
    if count == 0 || count > 64 {
        return None;
    }
    // (меньше 16?, расстояние до 16, начало, размер): ближе к 16, при равенстве больше
    let mut list = Vec::new();
    for i in 0..count {
        let e = 6 + i * 16;
        let w = match *data.get(e)? {
            0 => 256,
            n => n as usize,
        };
        let (size, off) = (u32le(data, e + 8)?, u32le(data, e + 12)?);
        let end = off.checked_add(size)?;
        if end <= data.len() {
            list.push((w < N, w.abs_diff(N), off, end));
        }
    }
    list.sort();
    list.into_iter().find_map(|(_, _, off, end)| {
        let d = &data[off..end];
        if d.starts_with(&PNG_SIG) {
            png(d)
        } else {
            bmp(d)
        }
    })
}

/// BMP внутри ICO: заголовок BITMAPINFOHEADER, высота вдвое больше (картинка и маска), строки
/// снизу вверх; поддерживаются 32 и 24 бита без сжатия.
fn bmp(d: &[u8]) -> Option<(Vec<u8>, usize, usize)> {
    let hdr = u32le(d, 0)?;
    let (w, h2, bpp) = (u32le(d, 4)?, u32le(d, 8)?, u16le(d, 14)?);
    let (h, comp, used) = (h2 / 2, u32le(d, 16)?, u32le(d, 32)?);
    if hdr < 40 || comp != 0 || !(bpp == 24 || bpp == 32) || w == 0 || w > 256 || h == 0 || h > 256 {
        return None;
    }
    let start = hdr.checked_add(used.min(256).checked_mul(4)?)?;
    let stride = (w * bpp).div_ceil(32) * 4;
    let mask_stride = w.div_ceil(32) * 4;
    let xor = d.get(start..start.checked_add(stride * h)?)?;
    let mask = d.get(start + stride * h..start + stride * h + mask_stride * h);
    let bytes = bpp / 8;
    let mut px = vec![0u8; w * h * 4];
    let mut any_alpha = false;
    for y in 0..h {
        let row = &xor[(h - 1 - y) * stride..];
        for x in 0..w {
            let p = &row[x * bytes..x * bytes + bytes];
            let i = (y * w + x) * 4;
            px[i..i + 3].copy_from_slice(&[p[2], p[1], p[0]]);
            px[i + 3] = if bytes == 4 { p[3] } else { 255 };
            any_alpha |= px[i + 3] != 0;
        }
    }
    // без своей прозрачности (24 бита или нулевая альфа) её задаёт маска: бит 1 - прозрачно
    if !(bytes == 4 && any_alpha) {
        for y in 0..h {
            for x in 0..w {
                let hole = mask.map(|m| m[(h - 1 - y) * mask_stride + x / 8] >> (7 - x % 8) & 1 == 1).unwrap_or(false);
                px[(y * w + x) * 4 + 3] = if hole { 0 } else { 255 };
            }
        }
    }
    Some((px, w, h))
}

/// Приводит картинку к 16x16: усреднение по площади с учётом прозрачности, мелкие - ближайшим.
pub fn scale(px: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; N * N * 4];
    for dy in 0..N {
        for dx in 0..N {
            let (x0, y0) = (dx * w / N, dy * h / N);
            let (x1, y1) = (((dx + 1) * w / N).max(x0 + 1), ((dy + 1) * h / N).max(y0 + 1));
            let (mut sum, mut a_sum, mut n) = ([0usize; 3], 0usize, 0usize);
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = &px[(y * w + x) * 4..][..4];
                    let a = p[3] as usize;
                    for c in 0..3 {
                        sum[c] += p[c] as usize * a;
                    }
                    a_sum += a;
                    n += 1;
                }
            }
            let o = (dy * N + dx) * 4;
            for c in 0..3 {
                out[o + c] = sum[c].checked_div(a_sum).unwrap_or(0) as u8;
            }
            out[o + 3] = (a_sum / n) as u8;
        }
    }
    out
}
