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

# Re-render the app icon (concept 1) and regenerate every icon size.
icon:
    cd scripts/icon && python3 concept_1.py
    cp apps/desktop/src-tauri/icons/candidates/concept-1.png apps/desktop/src-tauri/icons/source.png
    cd apps/desktop && cargo tauri icon src-tauri/icons/source.png -o src-tauri/icons
    rm -rf apps/desktop/src-tauri/icons/android apps/desktop/src-tauri/icons/ios apps/desktop/src-tauri/icons/Square*.png apps/desktop/src-tauri/icons/StoreLogo.png
    cp apps/desktop/src-tauri/icons/128x128@2x.png apps/desktop/src/assets/norn-mark.png

# Linux dev builds: register a (hidden) desktop entry so GNOME/KDE show the
# Norn icon in the dock and task switcher. Remove with `just desktop-entry-remove`.
desktop-entry:
    mkdir -p ~/.local/share/applications
    printf '%s\n' '[Desktop Entry]' 'Type=Application' 'Name=Norn (dev)' \
      'Exec={{justfile_directory()}}/target/debug/norn-desktop' \
      'Icon={{justfile_directory()}}/apps/desktop/src-tauri/icons/icon.png' \
      'StartupWMClass=norn-desktop' 'NoDisplay=true' 'Terminal=false' \
      > ~/.local/share/applications/dev.norn.desktop.desktop
    -update-desktop-database ~/.local/share/applications

desktop-entry-remove:
    rm -f ~/.local/share/applications/dev.norn.desktop.desktop
    -update-desktop-database ~/.local/share/applications
