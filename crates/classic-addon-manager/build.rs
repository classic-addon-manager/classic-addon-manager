// Apart from `local_harness_files`, everything here is Windows-only, for other targets the script emits nothing else.
fn main() {
    local_harness_files();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // Windows builds use the GNU toolchain: its linker keeps the symbol table in the exe, so panic backtraces in app.log
    // name their functions. MSVC only writes symbols to a PDB, which isn't shipped.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("gnu") {
        panic!("Windows builds need the GNU toolchain (`rustup default stable-x86_64-pc-windows-gnu`), see README.md");
    }

    // Windows gives the main thread (where gpui lays out and paints) a 1 MiB stack by default, Linux 8 MiB. Reserve
    // 8 MiB on Windows too: rendering recurses once per nesting level of a Markdown document, and even the depth that
    // `markdown_html::MAX_DEPTH` allows overflows 1 MiB in debug builds. Only address space is reserved up front.
    println!("cargo:rustc-link-arg-bins=-Wl,--stack,8388608");

    // Application icon (resources/windows/app.rc). `manifest_required` turns a missing resource compiler into a build
    // error, otherwise the exe, title bar and taskbar would silently get the generic Windows icon.
    println!("cargo:rerun-if-changed=resources/windows");
    embed_resource::compile("resources/windows/app.rc", embed_resource::ParamsIncludeDirs(["resources/windows"]))
        .manifest_required()
        .unwrap();
}

/// The dev harness (tests/, see AGENTS.md) includes the fixtures, scenes and perf cases an agent writes for its task
/// when they exist. They live in the gitignored `tests/local/`, so a fresh checkout has none and needs these cfgs to
/// skip them.
fn local_harness_files() {
    println!("cargo:rustc-check-cfg=cfg(cam_local_fixtures, cam_local_scenes, cam_local_perf)");
    let dir = std::path::Path::new("tests/local");
    // Watching a missing path would rerun the script on every build, so watch tests/ until local/ exists.
    println!("cargo:rerun-if-changed={}", if dir.exists() { "tests/local" } else { "tests" });
    for (file, cfg) in
        [("fixtures.rs", "cam_local_fixtures"), ("scenes.rs", "cam_local_scenes"), ("perf.rs", "cam_local_perf")]
    {
        if dir.join(file).exists() {
            println!("cargo:rustc-cfg={cfg}");
        }
    }
}
