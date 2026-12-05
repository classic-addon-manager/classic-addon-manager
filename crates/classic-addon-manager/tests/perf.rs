//! `just perf [FILTER...]`: times the frames of every case (or those whose name contains a filter) and compares the
//! medians with the baseline that `just perf-baseline` saved on this machine. Writes
//! `target/harness/<renderer>/perf/report.json`. See AGENTS.md.
//!
//! A frame is what the app does on the UI thread for one redraw: layout, prepaint and paint of the window, all of it
//! for scenes, only what changed for cases that don't `refresh`. The GPU's share is left out, the harness reads
//! frames back and would time that instead.
//!
//! Memory: `heap_kib` is what the open scene holds on the Rust heap (counted by this binary's allocator, from before
//! the app started to after its frames), `allocs_per_frame` the heap allocations of one frame. Native allocations
//! (DirectWrite, the GPU driver) only show in the run's peak private memory printed at the end.
mod harness;

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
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
/// Heap changes smaller than this are noise whatever the ratio.
const HEAP_NOISE_KIB: u64 = 256;

/// The system allocator, counting live bytes and allocations.
struct Counting;

static LIVE_BYTES: AtomicU64 = AtomicU64::new(0);
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

// SAFETY: forwards every call to `System` unchanged, the counters are only read.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        LIVE_BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        LIVE_BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE_BYTES.fetch_sub(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        LIVE_BYTES.fetch_add(new_size as u64, Ordering::Relaxed);
        LIVE_BYTES.fetch_sub(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Peak private memory of this process in KiB (peak resident memory on Linux).
fn peak_private_kib() -> Option<u64> {
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct Counters {
            cb: u32,
            page_faults: u32,
            fields: [usize; 9],
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> isize;
            fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
        }
        let mut c = Counters { cb: size_of::<Counters>() as u32, ..Default::default() };
        // SAFETY: `c` is a PROCESS_MEMORY_COUNTERS of the size given, the pseudo handle needs no closing.
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) } != 0;
        // PeakPagefileUsage: the peak commit charge, private bytes
        ok.then(|| c.fields[7] as u64 / 1024)
    }
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
        line.split_whitespace().nth(1)?.parse().ok()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    None
}

/// Every local scene redrawn as it is, then the local cases of `tests/local/perf.rs`.
fn cases() -> Vec<PerfCase> {
    let mut cases: Vec<PerfCase> = scenes::all()
        .into_iter()
        .map(|s| PerfCase {
            name: s.name,
            about: "full redraw",
            world: s.world,
            act: s.act,
            before_frame: |_, _| {},
            refresh: true,
        })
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
    #[serde(default)]
    heap_kib: u64,
    #[serde(default)]
    allocs_per_frame: u64,
}

impl Stats {
    fn of(mut frames: Vec<Duration>) -> Self {
        frames.sort();
        let at = |q: f64| frames[((frames.len() - 1) as f64 * q).round() as usize].as_micros() as u64;
        let mean = frames.iter().sum::<Duration>() / frames.len() as u32;
        Self {
            median_us: at(0.5),
            p90_us: at(0.9),
            max_us: at(1.0),
            mean_us: mean.as_micros() as u64,
            heap_kib: 0,
            allocs_per_frame: 0,
        }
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
    #[serde(skip_serializing_if = "Option::is_none")]
    baseline_heap_kib: Option<u64>,
    /// `bigger`, `smaller`, `same` or `no-baseline`, for `heap_kib`.
    memory: &'static str,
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
        let heap_before = LIVE_BYTES.load(Ordering::Relaxed);
        let mut session = Session::open(&(case.world)(), true);
        let mut stage = session.stage();
        (case.act)(&mut stage);
        let mut frames = Vec::with_capacity(FRAMES);
        let mut allocations = 0;
        for n in 0..WARMUP_FRAMES + FRAMES {
            (case.before_frame)(&mut stage, n);
            stage.driver.run_until_parked();
            stage.driver.next_frame(stage.window);
            let allocs_before = ALLOCATIONS.load(Ordering::Relaxed);
            let started = Instant::now();
            stage.window(|window, cx| {
                if case.refresh {
                    window.refresh();
                }
                window.draw(cx).clear(cx);
            });
            if n >= WARMUP_FRAMES {
                frames.push(started.elapsed());
                allocations += ALLOCATIONS.load(Ordering::Relaxed) - allocs_before;
            }
        }
        let heap_kib = LIVE_BYTES.load(Ordering::Relaxed).saturating_sub(heap_before) / 1024;
        drop(session);

        let mut stats = Stats::of(frames);
        stats.heap_kib = heap_kib;
        stats.allocs_per_frame = allocations / FRAMES as u64;
        let before = baseline.get(case.name).copied();
        let ratio = before.map(|b| stats.median_us as f64 / b.median_us.max(1) as f64);
        let verdict = match before {
            None => "no-baseline",
            Some(b) if stats.median_us.abs_diff(b.median_us) < NOISE.as_micros() as u64 => "same",
            Some(_) if ratio.unwrap() > 1.0 + tolerance => "slower",
            Some(_) if ratio.unwrap() < 1.0 - tolerance => "faster",
            Some(_) => "same",
        };
        let before_heap = before.map(|b| b.heap_kib).filter(|&h| h > 0);
        let heap_ratio = before_heap.map(|b| stats.heap_kib as f64 / b as f64);
        let memory = match before_heap {
            None => "no-baseline",
            Some(b) if stats.heap_kib.abs_diff(b) < HEAP_NOISE_KIB => "same",
            Some(_) if heap_ratio.unwrap() > 1.0 + tolerance => "bigger",
            Some(_) if heap_ratio.unwrap() < 1.0 - tolerance => "smaller",
            Some(_) => "same",
        };
        println!(
            "{:<12} {:<22} median {:>6} us  p90 {:>6} us  max {:>6} us{}  heap {:>6} KiB{}  allocs/frame {:>5}",
            verdict,
            case.name,
            stats.median_us,
            stats.p90_us,
            stats.max_us,
            ratio.map(|r| format!("  ({:+.0}%)", (r - 1.0) * 100.0)).unwrap_or_default(),
            stats.heap_kib,
            heap_ratio.map(|r| format!(" ({:+.0}%)", (r - 1.0) * 100.0)).unwrap_or_default(),
            stats.allocs_per_frame,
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
            baseline_heap_kib: before_heap,
            memory,
        });
    }
    if let Some(peak) = peak_private_kib() {
        println!("peak private memory of the run: {} MiB", peak / 1024);
    }

    let path = out.join("report.json");
    std::fs::write(&path, serde_json::to_string_pretty(&entries).unwrap()).unwrap();
    println!("report: {}", path.display());
    if save_baseline {
        std::fs::write(&baseline_path, serde_json::to_string_pretty(&baseline).unwrap()).unwrap();
        println!("baseline saved: {}", baseline_path.display());
        return ExitCode::SUCCESS;
    }
    if entries.iter().any(|e| e.verdict == "slower" || e.memory == "bigger") {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
