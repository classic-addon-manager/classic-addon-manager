//! `just perf [FILTER...]`: times the frames of every case (or those whose name contains a filter) and compares the
//! medians with the baseline that `just perf-baseline` saved on this machine. Writes
//! `target/harness/<renderer>/perf/report.json`. See AGENTS.md.
//!
//! A frame is what the app does on the UI thread for one redraw: layout, prepaint and paint of the whole window. The
//! GPU's share is left out, the harness reads frames back and would time that instead.
mod harness;

use std::collections::BTreeMap;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use harness::scenes::{self, PerfCase};
use harness::{Session, local, out_dir};
use serde::{Deserialize, Serialize};

const WARMUP_FRAMES: usize = 10;
const FRAMES: usize = 120;
/// A median this much slower than the baseline fails the run. `CAM_PERF_TOLERANCE=0.3` loosens it.
const TOLERANCE: f64 = 0.15;
/// Changes smaller than this are noise whatever the ratio.
const NOISE: Duration = Duration::from_micros(50);

/// Every local scene redrawn as it is, then the local cases of `tests/local/perf.rs`.
fn cases() -> Vec<PerfCase> {
    let mut cases: Vec<PerfCase> = scenes::all()
        .into_iter()
        .map(|s| PerfCase { name: s.name, about: "full redraw", world: s.world, act: s.act, before_frame: |_, _| {} })
        .collect();
    cases.extend(local::perf_cases());
    cases
}

#[derive(Serialize, Deserialize, Clone, Copy)]
struct Stats {
    median_us: u64,
    p90_us: u64,
    max_us: u64,
    mean_us: u64,
}

impl Stats {
    fn of(mut frames: Vec<Duration>) -> Self {
        frames.sort();
        let at = |q: f64| frames[((frames.len() - 1) as f64 * q).round() as usize].as_micros() as u64;
        let mean = frames.iter().sum::<Duration>() / frames.len() as u32;
        Self { median_us: at(0.5), p90_us: at(0.9), max_us: at(1.0), mean_us: mean.as_micros() as u64 }
    }
}

#[derive(Serialize)]
struct Entry {
    name: &'static str,
    about: &'static str,
    frames: usize,
    #[serde(flatten)]
    stats: Stats,
    #[serde(skip_serializing_if = "Option::is_none")]
    baseline_median_us: Option<u64>,
    /// Median against the baseline's: 1.25 is 25% slower.
    #[serde(skip_serializing_if = "Option::is_none")]
    ratio: Option<f64>,
    /// `slower`, `faster`, `same` or `no-baseline`.
    verdict: &'static str,
}

fn main() -> ExitCode {
    if cfg!(debug_assertions) {
        eprintln!("note: timing an unoptimized build. `just perf` builds with the perf profile.");
    }
    let mut save_baseline = false;
    let mut filters = Vec::new();
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--baseline" => save_baseline = true,
            flag if flag.starts_with('-') => {}
            _ => filters.push(arg),
        }
    }
    let tolerance = std::env::var("CAM_PERF_TOLERANCE").ok().and_then(|t| t.parse().ok()).unwrap_or(TOLERANCE);
    let selected: Vec<PerfCase> = cases()
        .into_iter()
        .filter(|c| filters.is_empty() || filters.iter().any(|f| c.name.contains(f.as_str())))
        .collect();
    if selected.is_empty() {
        let all = cases();
        if all.is_empty() {
            eprintln!("No perf cases. Add scenes or cases in tests/local/ (see AGENTS.md).");
        } else {
            eprintln!("No case matches {filters:?}. Cases:");
        }
        for case in all {
            eprintln!("  {:<22} {}", case.name, case.about);
        }
        return ExitCode::from(2);
    }

    let out = out_dir().join("perf");
    std::fs::create_dir_all(&out).unwrap();
    let baseline_path = out.join("baseline.json");
    let mut baseline: BTreeMap<String, Stats> =
        std::fs::read(&baseline_path).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default();

    let mut entries = Vec::new();
    for case in selected {
        let mut session = Session::open(&(case.world)(), true);
        let mut stage = session.stage();
        (case.act)(&mut stage);
        let mut frames = Vec::with_capacity(FRAMES);
        for n in 0..WARMUP_FRAMES + FRAMES {
            (case.before_frame)(&mut stage, n);
            stage.driver.run_until_parked();
            let started = Instant::now();
            stage.window(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            if n >= WARMUP_FRAMES {
                frames.push(started.elapsed());
            }
        }
        drop(session);

        let stats = Stats::of(frames);
        let before = baseline.get(case.name).copied();
        let ratio = before.map(|b| stats.median_us as f64 / b.median_us.max(1) as f64);
        let verdict = match before {
            None => "no-baseline",
            Some(b) if stats.median_us.abs_diff(b.median_us) < NOISE.as_micros() as u64 => "same",
            Some(_) if ratio.unwrap() > 1.0 + tolerance => "slower",
            Some(_) if ratio.unwrap() < 1.0 - tolerance => "faster",
            Some(_) => "same",
        };
        println!(
            "{:<12} {:<22} median {:>6} us  p90 {:>6} us  max {:>6} us{}",
            verdict,
            case.name,
            stats.median_us,
            stats.p90_us,
            stats.max_us,
            ratio.map(|r| format!("  ({:+.0}% vs baseline)", (r - 1.0) * 100.0)).unwrap_or_default()
        );
        if save_baseline {
            baseline.insert(case.name.to_owned(), stats);
        }
        entries.push(Entry {
            name: case.name,
            about: case.about,
            frames: FRAMES,
            stats,
            baseline_median_us: before.map(|b| b.median_us),
            ratio,
            verdict,
        });
    }

    let path = out.join("report.json");
    std::fs::write(&path, serde_json::to_string_pretty(&entries).unwrap()).unwrap();
    println!("report: {}", path.display());
    if save_baseline {
        std::fs::write(&baseline_path, serde_json::to_string_pretty(&baseline).unwrap()).unwrap();
        println!("baseline saved: {}", baseline_path.display());
        return ExitCode::SUCCESS;
    }
    if entries.iter().any(|e| e.verdict == "slower") { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}
