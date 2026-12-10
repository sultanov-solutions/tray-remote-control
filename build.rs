// Встраивает значок и сведения о программе в файлы под Windows (их показывают Проводник и панель задач).
fn main() {
    println!("cargo:rerun-if-changed=assets/vmtray.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    if !cfg!(windows) {
        // сборка под Windows с Linux: инструменты mingw
        res.set_windres_path("x86_64-w64-mingw32-windres");
        res.set_ar_path("x86_64-w64-mingw32-ar");
    }
    res.set_icon("assets/vmtray.ico");
    res.set("ProductName", "VmTray");
    res.set("FileDescription", "VmTray");
    res.compile().expect("значок программы");
}
