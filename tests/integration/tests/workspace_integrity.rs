//! Workspace integration tests.
//!
//! These tests verify properties that only hold at the workspace level:
//! that all crates compile and link together, that versioning stays in
//! lockstep, and that the public surface crates agree with each other.

/// Every engine crate must export the workspace version. This keeps
/// lockstep versioning enforced by CI rather than by convention.
const CRATE_VERSIONS: &[(&str, &str)] = &[
    ("rustium-core", rustium_core::VERSION),
    ("rustium-css", rustium_css::VERSION),
    ("rustium-dom", rustium_dom::VERSION),
    ("rustium-html", rustium_html::VERSION),
    ("rustium-image", rustium_image::VERSION),
    ("rustium-js", rustium_js::VERSION),
    ("rustium-layout", rustium_layout::VERSION),
    ("rustium-network", rustium_network::VERSION),
    ("rustium-platform", rustium_platform::VERSION),
    ("rustium-renderer", rustium_renderer::VERSION),
    ("rustium-security", rustium_security::VERSION),
    ("rustium-shell", rustium_shell::VERSION),
    ("rustium-storage", rustium_storage::VERSION),
    ("rustium-style", rustium_style::VERSION),
    ("rustium-svg", rustium_svg::VERSION),
    ("rustium-text", rustium_text::VERSION),
    ("rustium-wasm", rustium_wasm::VERSION),
    ("rustium-webapi", rustium_webapi::VERSION),
];

#[test]
fn all_engine_crates_share_the_workspace_version() {
    let core = rustium_core::VERSION;
    for (name, version) in CRATE_VERSIONS {
        assert_eq!(
            *version, core,
            "crate `{name}` diverged from the workspace version `{core}`"
        );
    }
}

#[test]
fn shell_reports_consistent_engine_identity() {
    let info = rustium_shell::engine_info();
    assert_eq!(info.version.to_string(), rustium_core::VERSION);
    assert_eq!(rustium_core::NAME, "Rustium");
}
