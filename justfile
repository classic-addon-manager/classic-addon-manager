# Task runner for the GPUI client. Run `just` to list recipes.

mod gen 'tools/gen.just'

# `just` defaults to `sh` on Windows; PowerShell is always there and every recipe is a plain command.
set windows-shell := ["powershell.exe", "-NoLogo", "-Command"]

# Git Bash puts Git's mingw64/bin first on PATH. Its DLLs crash the MSYS2 linker.
path_without_git_mingw := if os() == "windows" { replace_regex(env("PATH"), '(?i)[^;]*\\Git\\mingw64\\bin(;|$)', '') } else { env("PATH") }
export PATH := path_without_git_mingw

[private]
default:
    @just --list --unsorted

# Build the application (debug)
build:
    cargo build

# Build the application for production (optimised, Cargo.lock enforced)
build-prod:
    cargo build --release --locked

# Build (debug) and run the application, ARGS are passed to the binary, e.g. `just run --check-updates`
run *ARGS:
    cargo run -- {{ ARGS }}

# Build (production) and run the application
run-prod *ARGS:
    cargo run --release --locked -- {{ ARGS }}

# Rebuild and restart on source changes (needs `cargo install cargo-watch`)
dev:
    cargo watch -w crates -w Cargo.toml -x run

# Type-check without producing a binary
check:
    cargo check --all-targets

# Run the test suite
test *ARGS:
    cargo test {{ ARGS }}

# Lint with clippy, warnings are errors
lint:
    cargo clippy --all-targets -- -D warnings
    cargo clippy -p classic-addon-manager --test shots --test perf -- -D warnings

# Format the sources
fmt:
    cargo fmt

# Verify formatting without changing files
fmt-check:
    cargo fmt --check

# Everything CI should gate on
ci: fmt-check lint test

# Remove build artifacts
clean:
    cargo clean

# Bump the version (`just version major|minor|patch`, default patch) or set it explicitly (`just version 3.3.0`)
version target="patch":
    cargo run --quiet --manifest-path tools/setversion/Cargo.toml --target-dir target/setversion -- {{ target }}
    cargo update --workspace --offline --quiet

# --- Containers ---------------------------------------------------------------------------------------------------

# Podman if installed (Linux only, needs sh), else Docker. `CONTAINER_ENGINE` overrides.
container := if os() == "linux" { env("CONTAINER_ENGINE", `command -v podman >/dev/null 2>&1 && echo podman || echo docker`) } else { env("CONTAINER_ENGINE", "docker") }

# --- Dev harness (see AGENTS.md) ----------------------------------------------------------------------------------

harness_image := "classic-addon-manager-harness"
# SELinux label for the bind mount
harness_mount_flags := if os() == "linux" { ":Z" } else { "" }
# Sources, shared cargo caches and a separate target volume (container-built objects)
harness_volumes := '-v "' + justfile_directory() + ':/src' + harness_mount_flags + '" -v classic-addon-manager-cargo-registry:/usr/local/cargo/registry -v classic-addon-manager-cargo-git:/usr/local/cargo/git -v classic-addon-manager-harness-target:/target'
# tests/local/main.rs is a test target only when it exists
harness_local_tests := if path_exists(justfile_directory() / "crates/classic-addon-manager/tests/local/main.rs") == "true" { "--test local" } else { "" }

# Render scenes to PNGs
shot *FILTER:
    cargo test -p classic-addon-manager --test shots -- {{ FILTER }}

# Render scenes and save them as the baseline
shot-baseline *FILTER:
    cargo test -p classic-addon-manager --test shots -- --baseline {{ FILTER }}

# Render scenes and diff them against the baseline
shot-diff *FILTER:
    cargo test -p classic-addon-manager --test shots -- --diff {{ FILTER }}

# Time perf cases against the baseline
perf *FILTER:
    cargo test -p classic-addon-manager --profile perf --test perf -- {{ FILTER }}

# Time perf cases and save them as the baseline
perf-baseline *FILTER:
    cargo test -p classic-addon-manager --profile perf --test perf -- --baseline {{ FILTER }}

# Run local behaviour tests and the harness smoke test
test-ui *FILTER:
    cargo test -p classic-addon-manager --test smoke {{ harness_local_tests }} -- {{ FILTER }}

# Run a recipe in the Linux container, e.g. `just linux shot`
linux +RECIPE:
    {{ container }} build -t {{ harness_image }} -f tools/harness/Containerfile tools/harness
    {{ container }} run --rm {{ harness_volumes }} -e CARGO_TARGET_DIR=/target {{ harness_image }} just {{ RECIPE }}

# --- AppImage (Linux) ---------------------------------------------------------------------------------------------

builder_image := "classic-addon-manager-appimage-builder"

# Build the AppImage into dist/ (optimised, Cargo.lock enforced)
[linux]
appimage:
    {{ container }} build -t {{ builder_image }} -f tools/appimage/Containerfile tools/appimage
    {{ container }} run --rm \
        -v "{{ justfile_directory() }}:/src:Z" \
        -v classic-addon-manager-cargo-registry:/usr/local/cargo/registry \
        -v classic-addon-manager-cargo-git:/usr/local/cargo/git \
        {{ builder_image }} bash tools/appimage/build.sh dist
