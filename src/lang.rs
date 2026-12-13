// Язык интерфейса: механизм и общие тексты - в ядре (`trc_core::lang`), здесь тексты самого трея
// (lang/<код>.json, вшиты в программу). Папка lang рядом с программой (load_dir) может заменить
// любые тексты, и общие, и трея, или добавить новый язык.

pub use trc_core::lang::*;
use std::sync::Once;

/// Вливает тексты трея в ядро один раз, до первого текста; load_dir их сохраняет.
pub fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        extend("ru", include_str!("../lang/ru.json"));
        extend("en", include_str!("../lang/en.json"));
    });
}

/// Текст по ключу (тексты трея уже влиты).
pub fn t(key: &str) -> &'static str {
    init();
    trc_core::lang::t(key)
}

/// Текст с подстановками: tr!("menu.machine_down", name = name). Значение - всё, что умеет to_string.
#[macro_export]
macro_rules! tr {
    ($key:literal $(, $n:ident = $v:expr)* $(,)?) => {
        $crate::lang::fill($crate::lang::t($key), &[$((stringify!($n), ($v).to_string())),*])
    };
}
