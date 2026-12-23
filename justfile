# Norn development commands. Run `just` to list them.

default:
    @just --list

# Run the desktop app with hot reload (builds nornd and norn first).
dev:
    cd apps/desktop && cargo tauri dev

# Same, but isolated under /tmp/norn-dev instead of your real Norn data.
dev-isolated:
    cd apps/desktop && NORN_HOME=/tmp/norn-dev cargo tauri dev

# Regenerate TypeScript types from the Rust protocol definitions.
gen-types:
    cargo test -q -p norn-protocol -p norn-desktop export_bindings

# Everything CI checks.
check: fmt-check lint test web-check

fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all -- --check

lint:
    cargo clippy --workspace --all-targets -- -D warnings

test:
    cargo test --workspace

web-check:
    cd apps/desktop && pnpm typecheck && pnpm lint && pnpm exec vite build

# Release build of the desktop app and its bundles.
build:
    cd apps/desktop && cargo tauri build
