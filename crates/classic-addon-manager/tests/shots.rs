//! Screenshots of the scenes (every scene, or those whose name contains a filter), written to
//! `target/harness/<renderer>/shots/<scene>/actual.png` with a `report.json` next to them. See AGENTS.md.
//!
//! - `just shot`: renders, nothing else.
//! - `just shot-baseline` (`--baseline`): also saves the renders as the baseline to compare later runs with.
//! - `just shot-diff` (`--diff`): also compares the renders with the baseline and fails when pixels changed.
mod harness;

use std::path::PathBuf;
use std::process::ExitCode;

use harness::{diff, out_dir, scenes};
use serde::Serialize;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Render,
    Baseline,
    Diff,
}

#[derive(Serialize)]
struct Report {
    renderer: &'static str,
    scenes: Vec<Entry>,
}

#[derive(Serialize)]
struct Entry {
    name: &'static str,
    about: &'static str,
    /// `rendered`, `saved` (as the baseline), `same`, `changed` or `no-baseline`.
    status: &'static str,
    actual: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    baseline: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diff: Option<PathBuf>,
    differing_pixels: usize,
    size_mismatch: bool,
    /// False when the window still changed after a second of frames, the capture may then show a transition.
    settled: bool,
    /// Requests no fixture answered: the screen may show an error or empty state because of them.
    unanswered_requests: Vec<String>,
}

/// `target/harness/<renderer>/shots-baseline/dashboard@1x.png`. It sits next to `shots/`, whose scene folders every
/// run replaces, and keeps the scale in the name so a baseline of another scale is never compared.
fn baseline_path(scene: &str, scale: f32) -> PathBuf {
    out_dir().join("shots-baseline").join(format!("{scene}@{scale}x.png"))
}

fn main() -> ExitCode {
    let mut mode = Mode::Render;
    let mut filters = Vec::new();
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--baseline" => mode = Mode::Baseline,
            "--diff" => mode = Mode::Diff,
            flag if flag.starts_with('-') => {}
            _ => filters.push(arg),
        }
    }
    let selected = scenes::matching(&filters);
    if selected.is_empty() {
        let all = scenes::all();
        if all.is_empty() {
            eprintln!("No scenes. Add them to tests/local/scenes.rs (see AGENTS.md).");
        } else {
            eprintln!("No scene matches {filters:?}. Scenes:");
        }
        for scene in all {
            eprintln!("  {:<22} {}", scene.name, scene.about);
        }
        return ExitCode::from(2);
    }

    let out = out_dir().join("shots");
    let mut entries = Vec::new();
    for scene in selected {
        let dir = out.join(scene.name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut session = scene.open(true);
        let capture = match session.capture() {
            Ok(capture) => capture,
            Err(e) => {
                eprintln!("{}: capture failed: {e:#}", scene.name);
                return ExitCode::FAILURE;
            }
        };
        let unanswered_requests = session.misses();
        drop(session);

        let actual = dir.join("actual.png");
        capture.image.save(&actual).unwrap();
        let mut entry = Entry {
            name: scene.name,
            about: scene.about,
            status: "rendered",
            actual,
            baseline: None,
            diff: None,
            differing_pixels: 0,
            size_mismatch: false,
            settled: capture.settled,
            unanswered_requests,
        };
        let baseline = baseline_path(scene.name, capture.scale);
        match mode {
            Mode::Render => {}
            Mode::Baseline => {
                std::fs::create_dir_all(baseline.parent().unwrap()).unwrap();
                capture.image.save(&baseline).unwrap();
                entry.status = "saved";
                entry.baseline = Some(baseline);
            }
            Mode::Diff => match image::open(&baseline) {
                Ok(expected) => {
                    let expected = expected.to_rgba8();
                    let comparison = diff::compare(&expected, &capture.image);
                    entry.differing_pixels = comparison.differing;
                    entry.size_mismatch = comparison.size_mismatch;
                    entry.status = "same";
                    if !comparison.passed() {
                        entry.status = "changed";
                        expected.save(dir.join("baseline.png")).unwrap();
                        if let Some(image) = comparison.diff {
                            let path = dir.join("diff.png");
                            image.save(&path).unwrap();
                            entry.diff = Some(path);
                        }
                    }
                    entry.baseline = Some(baseline);
                }
                Err(_) => entry.status = "no-baseline",
            },
        }
        println!(
            "{:<12} {:<22} {}{}",
            entry.status,
            entry.name,
            match entry.status {
                "changed" if entry.size_mismatch => "size changed".to_owned(),
                "changed" => format!("{} pixels differ", entry.differing_pixels),
                "saved" => entry.baseline.as_ref().unwrap().display().to_string(),
                _ => entry.actual.display().to_string(),
            },
            if entry.settled { "" } else { " (still moving)" }
        );
        for request in &entry.unanswered_requests {
            println!("             unanswered: {request}");
        }
        entries.push(entry);
    }

    let report = Report { renderer: harness::driver::renderer_key(), scenes: entries };
    let path = out.join("report.json");
    std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap()).unwrap();
    println!("report: {}", path.display());
    if mode != Mode::Diff {
        return ExitCode::SUCCESS;
    }
    if report.scenes.iter().any(|e| e.status == "no-baseline") {
        println!("Scenes without a baseline were only rendered. `just shot-baseline <scene>` saves one.");
    }
    if report.scenes.iter().any(|e| e.status == "changed") {
        println!("Look at actual.png, baseline.png and diff.png of each changed scene.");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
