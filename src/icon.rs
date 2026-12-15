//! Значок в трее рисуется программой, без файла картинки: скруглённая плашка цвета состояния
//! и знак поверх неё (число машин на связи, «!» при потере связи, «…» во время команды).

use tray_icon::Icon;

#[derive(Clone, Copy, PartialEq)]
pub struct Color(pub u8, pub u8, pub u8);

impl Color {
    pub const GREEN: Color = Color(40, 165, 80);
    pub const AMBER: Color = Color(230, 160, 0);
    pub const RED: Color = Color(205, 55, 45);
    pub const GRAY: Color = Color(130, 130, 130);
}

const SIZE: usize = 32;

/// Знаки 5x7: по строке на ряд точек, старший бит слева.
fn glyph(c: char) -> [u8; 7] {
    match c {
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
        '?' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b00000, 0b00100],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b10101], // «…»
        _ => [0; 7],
    }
}

/// Плашка цвета `color` со знаками `text` (до двух знаков) по центру.
pub fn badge(color: Color, text: &str) -> Icon {
    let mut px = vec![0u8; SIZE * SIZE * 4];
    let radius = 7.0f32;
    let max = SIZE as f32 - 1.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            // расстояние до скруглённого прямоугольника: по нему получается сглаженный край
            let (fx, fy) = (x as f32, y as f32);
            let dx = (radius - fx).max(fx - (max - radius)).max(0.0);
            let dy = (radius - fy).max(fy - (max - radius)).max(0.0);
            let dist = (dx * dx + dy * dy).sqrt() - radius;
            let alpha = (0.5 - dist).clamp(0.0, 1.0);
            let i = (y * SIZE + x) * 4;
            px[i] = color.0;
            px[i + 1] = color.1;
            px[i + 2] = color.2;
            px[i + 3] = (alpha * 255.0) as u8;
        }
    }

    let chars: Vec<char> = text.chars().take(2).collect();
    // один знак рисуется крупнее (точка 4x4), два - помельче (3x3)
    let dot = if chars.len() <= 1 { 4 } else { 3 };
    let gap = dot;
    let width = chars.len() * 5 * dot + chars.len().saturating_sub(1) * gap;
    let left = (SIZE - width.min(SIZE)) / 2;
    let top = (SIZE - 7 * dot) / 2;
    for (n, c) in chars.iter().enumerate() {
        let rows = glyph(*c);
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if bits & (0b10000 >> rx) == 0 {
                    continue;
                }
                for sy in 0..dot {
                    for sx in 0..dot {
                        let x = left + n * (5 * dot + gap) + rx * dot + sx;
                        let y = top + ry * dot + sy;
                        if x < SIZE && y < SIZE {
                            let i = (y * SIZE + x) * 4;
                            px[i] = 255;
                            px[i + 1] = 255;
                            px[i + 2] = 255;
                            px[i + 3] = 255;
                        }
                    }
                }
            }
        }
    }
    Icon::from_rgba(px, SIZE as u32, SIZE as u32).expect("значок")
}

/// Цветная точка 16x16 для пунктов меню (состояние машины, службы, контейнера): точки и их размер.
pub fn dot_rgba(color: Color) -> (Vec<u8>, u32, u32) {
    const N: usize = 16;
    let mut px = vec![0u8; N * N * 4];
    let (center, radius) = (7.5f32, 5.0f32);
    for y in 0..N {
        for x in 0..N {
            let dist = ((x as f32 - center).powi(2) + (y as f32 - center).powi(2)).sqrt() - radius;
            let i = (y * N + x) * 4;
            px[i] = color.0;
            px[i + 1] = color.1;
            px[i + 2] = color.2;
            px[i + 3] = ((0.5 - dist).clamp(0.0, 1.0) * 255.0) as u8;
        }
    }
    (px, N as u32, N as u32)
}

/// Глобус 16x16 для сайтов без своего значка: серый круг, экватор и меридиан-эллипс.
/// Своя картинка пункта (16x16 RGBA) с точкой состояния в правом нижнем углу, с прозрачной каймой.
pub fn with_dot(px: &[u8], color: Color) -> Vec<u8> {
    let mut out = px.to_vec();
    let (c, r) = (12.0f32, 3.2f32);
    for y in 0..16 {
        for x in 0..16 {
            let d = ((x as f32 - c).powi(2) + (y as f32 - c).powi(2)).sqrt();
            let i = (y * 16 + x) * 4;
            let rim = (d - r - 1.2).clamp(0.0, 1.0);
            out[i + 3] = (out[i + 3] as f32 * rim) as u8;
            let a = (r + 0.5 - d).clamp(0.0, 1.0);
            if a > 0.0 {
                out[i..i + 4].copy_from_slice(&[color.0, color.1, color.2, (a * 255.0) as u8]);
            }
        }
    }
    out
}

pub fn globe_rgba() -> &'static [u8] {
    static G: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    G.get_or_init(|| {
        const N: usize = 16;
        let mut px = vec![0u8; N * N * 4];
        let (c, r) = (7.5f32, 6.5f32);
        for y in 0..N {
            for x in 0..N {
                let (dx, dy) = (x as f32 - c, y as f32 - c);
                let d = (dx * dx + dy * dy).sqrt();
                // линии: край круга, экватор, эллипс меридиана (полуось 3 по горизонтали)
                let ring = (0.5 - (d - r).abs() + 0.5).clamp(0.0, 1.0);
                let equator = if d < r { (1.0 - dy.abs()).clamp(0.0, 1.0) } else { 0.0 };
                let e = ((dx / 3.2).powi(2) + (dy / r).powi(2)).sqrt() * 3.2;
                let meridian = if d < r { (1.0 - (e - 3.2).abs()).clamp(0.0, 1.0) } else { 0.0 };
                let a = ring.max(equator).max(meridian);
                let i = (y * N + x) * 4;
                px[i..i + 3].copy_from_slice(&[Color::GRAY.0, Color::GRAY.1, Color::GRAY.2]);
                px[i + 3] = (a * 255.0) as u8;
            }
        }
        px
    })
}
