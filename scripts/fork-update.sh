#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_DIR="$(dirname "$SCRIPT_DIR")"
APP_NAME="Cap - Development.app"
BUILD_PATH="$REPO_DIR/target/release/bundle/macos/$APP_NAME"
INSTALL_PATH="/Applications/$APP_NAME"
SIGNING_IDENTITY="cap-dev-signing"

cd "$REPO_DIR"

LOG_DIR="$HOME/Library/Logs/so.cap.desktop.dev"

usage() {
    echo "Usage: $0 <command>"
    echo ""
    echo "Commands:"
    echo "  sync        Sync with upstream and rebase blake/stable"
    echo "  build       Build release app"
    echo "  install     Build and install to /Applications (auto-tags)"
    echo "  launch      Launch app with proper stdout handling (for Raycast)"
    echo "  versions    List installed build versions"
    echo "  rollback    Rollback to a previous build version"
    echo "  pull        Just pull latest blake/stable (for servers)"
    echo "  status      Show branch status and pending changes"
    echo "  setup-hooks Install git hooks to prevent accidental merges"
    echo "  safe-merge  Safely merge from upstream (tagged releases only)"
    echo ""
}

sync_upstream() {
    echo "==> Fetching upstream..."
    git fetch upstream

    echo "==> Updating main branch..."
    git checkout main
    git pull upstream main
    git push origin main

    echo "==> Rebasing blake/stable onto main..."
    git checkout blake/stable
    git rebase main
    git push origin blake/stable --force-with-lease

    echo "==> Done! blake/stable is up to date with upstream."
}

build_release() {
    echo "==> Building release..."

    export CAP_FORK_BUILD=true
    export CAP_FORK_COMMIT=$(git rev-parse HEAD)
    export CAP_FORK_BUILD_DATE=$(date +%Y-%m-%d)

    echo "    Fork build: $CAP_FORK_COMMIT"
    echo "    Build date: $CAP_FORK_BUILD_DATE"

    pnpm tauri:build || true

    if [ ! -d "$BUILD_PATH" ]; then
        echo "Error: Build failed - $BUILD_PATH not found"
        exit 1
    fi

    echo "==> Signing app bundle (deep)..."
    codesign --force --deep --sign "$SIGNING_IDENTITY" --timestamp=none "$BUILD_PATH"

    echo "==> Verifying signature..."
    codesign --verify --deep --strict "$BUILD_PATH"

    echo "==> Build complete: $BUILD_PATH"
    echo "    Commit: $CAP_FORK_COMMIT"
}

install_app() {
    build_release

    echo "==> Removing old app..."
    rm -rf "$INSTALL_PATH"

    echo "==> Installing to /Applications..."
    ditto "$BUILD_PATH" "$INSTALL_PATH"

    echo "==> Removing quarantine flags..."
    xattr -cr "$INSTALL_PATH" || true

    echo "==> Signing app bundle (deep)..."
    codesign --force --deep --sign "$SIGNING_IDENTITY" --timestamp=none "$INSTALL_PATH"

    echo "==> Verifying signature..."
    codesign --verify --deep --strict --verbose=2 "$INSTALL_PATH"

    echo ""
    echo "==> Installed and signed! Signature info:"
    codesign -dv "$INSTALL_PATH" 2>&1 | grep -E "^(Identifier|Authority|TeamIdentifier)="

    tag_build
}

tag_build() {
    local date_tag
    date_tag="build/$(date +%Y-%m-%d)"
    local counter=1
    local final_tag="$date_tag"

    while git rev-parse "$final_tag" >/dev/null 2>&1; do
        counter=$((counter + 1))
        final_tag="${date_tag}.${counter}"
    done

    git tag -a "$final_tag" -m "Build installed on $(date)"
    echo ""
    echo "==> Tagged as: $final_tag"
    echo "    To rollback: ./scripts/fork-update.sh rollback $final_tag"
}

list_versions() {
    echo "==> Available build versions:"
    echo ""
    git tag -l 'build/*' --sort=-creatordate | while read -r tag; do
        local commit
        commit=$(git rev-list -n 1 "$tag" 2>/dev/null)
        local date
        date=$(git log -1 --format=%ci "$tag" 2>/dev/null | cut -d' ' -f1)
        local subject
        subject=$(git log -1 --format=%s "$commit" 2>/dev/null)
        printf "  %-20s %s  %s\n" "$tag" "$date" "$subject"
    done
    echo ""
    echo "To rollback: ./scripts/fork-update.sh rollback <version>"
}

rollback_to() {
    local version="${1:-}"

    if [ -z "$version" ]; then
        echo "Usage: $0 rollback <version>"
        echo ""
        echo "Available versions:"
        git tag -l 'build/*' --sort=-creatordate | head -10
        exit 1
    fi

    if ! git rev-parse "$version" >/dev/null 2>&1; then
        echo "Error: Version '$version' not found"
        echo ""
        echo "Available versions:"
        git tag -l 'build/*' --sort=-creatordate | head -10
        exit 1
    fi

    echo "==> Rolling back to $version..."
    git checkout "$version"

    echo "==> Rebuilding..."
    build_release

    echo "==> Removing old app..."
    rm -rf "$INSTALL_PATH"

    echo "==> Installing to /Applications..."
    ditto "$BUILD_PATH" "$INSTALL_PATH"

    echo "==> Removing quarantine flags..."
    xattr -cr "$INSTALL_PATH" || true

    echo "==> Signing app bundle (deep)..."
    codesign --force --deep --sign "$SIGNING_IDENTITY" --timestamp=none "$INSTALL_PATH"

    echo "==> Verifying signature..."
    codesign --verify --deep --strict --verbose=2 "$INSTALL_PATH"

    echo ""
    echo "==> Rolled back to $version"
    echo "    To return to latest: git checkout blake/stable && ./scripts/fork-update.sh install"
}

launch_app() {
    local binary="$INSTALL_PATH/Contents/MacOS/Cap - Development"

    if [ ! -f "$binary" ]; then
        echo "Error: App not installed at $INSTALL_PATH"
        echo "Run '$0 install' first."
        exit 1
    fi

    mkdir -p "$LOG_DIR"

    nohup "$binary" >"$LOG_DIR/stdout.log" 2>"$LOG_DIR/stderr.log" </dev/null &
    disown

    echo "Launched Cap - Development (PID: $!)"
    echo "Logs: $LOG_DIR/"
}

pull_latest() {
    echo "==> Pulling latest blake/stable..."
    git fetch origin
    git checkout blake/stable
    git reset --hard origin/blake/stable
    echo "==> Done! Local branch now matches origin exactly."
}

show_status() {
    echo "==> Current branch:"
    git branch --show-current
    echo ""
    echo "==> Commits ahead of upstream/main:"
    git log upstream/main..HEAD --oneline 2>/dev/null || echo "(fetch upstream first)"
    echo ""
    echo "==> Local changes:"
    git status --short
}

setup_hooks() {
    echo "==> Installing git hooks..."

    local git_dir
    git_dir=$(git rev-parse --git-dir)
    local hook_dir="$git_dir/hooks"
    mkdir -p "$hook_dir"

    cat > "$hook_dir/pre-merge-commit" << 'HOOK'
#!/bin/bash
echo ""
echo "⚠️  WARNING: You are about to create a merge commit!"
echo ""
echo "For fork maintenance, prefer:"
echo "  1. Cherry-pick specific commits: git cherry-pick <commit>"
echo "  2. Use safe-merge for releases: ./scripts/fork-update.sh safe-merge <tag>"
echo ""
echo "If you really want to merge, run: git merge --no-verify"
echo ""
exit 1
HOOK

    chmod +x "$hook_dir/pre-merge-commit"

    echo "==> Git hooks installed!"
    echo "    - pre-merge-commit: Prevents accidental merges"
    echo ""
    echo "To bypass: git merge --no-verify"
}

safe_merge() {
    local target="${1:-}"

    if [ -z "$target" ]; then
        echo "Usage: $0 safe-merge <tag>"
        echo ""
        echo "Available release tags from upstream:"
        git fetch upstream --tags 2>/dev/null
        git tag -l 'v*' --sort=-version:refname | head -10
        echo ""
        echo "Example: $0 safe-merge v0.4.5"
        exit 1
    fi

    git fetch upstream --tags

    if ! git rev-parse "$target" >/dev/null 2>&1; then
        echo "Error: Tag '$target' not found"
        exit 1
    fi

    local tag_type
    tag_type=$(git cat-file -t "$target" 2>/dev/null)
    if [ "$tag_type" != "tag" ] && [ "$tag_type" != "commit" ]; then
        echo "Error: '$target' is not a valid tag or commit"
        exit 1
    fi

    echo "==> Safe merge from: $target"
    echo ""

    local commits_to_add
    commits_to_add=$(git log --oneline "HEAD..$target" 2>/dev/null | wc -l | tr -d ' ')

    if [ "$commits_to_add" -eq 0 ]; then
        echo "Already up to date with $target"
        exit 0
    fi

    echo "Commits to be added: $commits_to_add"
    echo ""
    git log --oneline "HEAD..$target" | head -20
    echo ""

    read -p "Proceed with merge? (y/N) " -n 1 -r
    echo
    if [[ ! $REPLY =~ ^[Yy]$ ]]; then
        echo "Aborted."
        exit 1
    fi

    echo "==> Merging $target..."
    git merge "$target" --no-verify -m "Merge upstream $target into blake/stable"

    echo ""
    echo "==> Merge complete!"
    echo "    Now test: pnpm run dev:desktop"
    echo "    Then build: ./scripts/fork-update.sh install"
}

case "${1:-}" in
    sync)
        sync_upstream
        ;;
    build)
        build_release
        ;;
    install)
        install_app
        ;;
    launch)
        launch_app
        ;;
    versions)
        list_versions
        ;;
    rollback)
        rollback_to "${2:-}"
        ;;
    pull)
        pull_latest
        ;;
    status)
        show_status
        ;;
    setup-hooks)
        setup_hooks
        ;;
    safe-merge)
        safe_merge "${2:-}"
        ;;
    *)
        usage
        exit 1
        ;;
esac
