//! Windows executable resources: icon + version info (ADR-0059).
//! No-op on non-Windows hosts.

fn main() {
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/rustium.ico");
        res.set("FileDescription", "Rustium browser (pre-alpha window)");
        res.set("ProductName", "Rustium");
        res.set("LegalCopyright", "Rustium contributors");
        res.set("FileVersion", "0.1.0.0");
        res.set("ProductVersion", "0.1.0.0");
        res.compile().expect("compile Windows resources");
    }
}
