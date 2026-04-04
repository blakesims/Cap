#!/bin/bash
set -euo pipefail

CAP_REPO="$HOME/repos/cap/cap-wt/cap-stable"
APP_NAME="Cap - Development"
APP_PATH="/Applications/$APP_NAME.app"
SIGNING_IDENTITY="cap-dev-signing"
BUNDLE_DIR="$HOME/repos/cap/target-shared/release/bundle/macos"

cd "$CAP_REPO"

COMMIT=$(git rev-parse HEAD)
SHORT_COMMIT=$(git rev-parse --short HEAD)
BUILD_DATE=$(date +%Y-%m-%d)
BRANCH=$(git branch --show-current)

echo "Building Cap Desktop"
echo "  Branch: $BRANCH"
echo "  Commit: $SHORT_COMMIT"
echo "  Date:   $BUILD_DATE"
echo ""

osascript -e "quit app \"$APP_NAME\"" 2>/dev/null || true
sleep 1

echo "[1/5] Building Tauri app..."
CAP_FORK_BUILD=true \
CAP_FORK_COMMIT="$COMMIT" \
CAP_FORK_BUILD_DATE="$BUILD_DATE" \
pnpm tauri:build 2>&1 || true

BUILT_APP="$BUNDLE_DIR/$APP_NAME.app"

if [ ! -d "$BUILT_APP" ]; then
    echo "FATAL: No .app found at $BUILT_APP"
    exit 1
fi

echo "[2/5] Installing to /Applications..."
rm -rf "$APP_PATH"
cp -R "$BUILT_APP" "$APP_PATH"

echo "[3/5] Signing with $SIGNING_IDENTITY..."
if ! security find-identity -v -p codesigning | grep -q "$SIGNING_IDENTITY"; then
    echo "FATAL: Signing identity '$SIGNING_IDENTITY' not found in keychain"
    exit 1
fi
find "$APP_PATH/Contents/Frameworks" -name "*.dylib" \
    -exec codesign --force --sign "$SIGNING_IDENTITY" {} \;
find "$APP_PATH/Contents/Frameworks" -type d -name "*.framework" \
    -exec codesign --force --sign "$SIGNING_IDENTITY" {} \;
codesign --force --deep --sign "$SIGNING_IDENTITY" "$APP_PATH"

echo "[4/5] Clearing quarantine..."
xattr -cr "$APP_PATH"

echo "[5/5] Verifying..."
if ! codesign --verify --verbose "$APP_PATH" 2>&1; then
    echo "FATAL: Signature verification failed"
    exit 1
fi

DYLIB="$APP_PATH/Contents/Frameworks/Spacedrive.framework/Versions/A/Libraries/libavcodec.61.19.100.dylib"
if [ -f "$DYLIB" ]; then
    DYLIB_FLAGS=$(codesign -dvvv "$DYLIB" 2>&1 | grep "flags=" | head -1)
    BINARY_FLAGS=$(codesign -dvvv "$APP_PATH/Contents/MacOS/$APP_NAME" 2>&1 | grep "flags=" | head -1)
    if echo "$DYLIB_FLAGS" | grep -q "runtime" && ! echo "$BINARY_FLAGS" | grep -q "runtime"; then
        echo "FATAL: Dylib has hardened runtime but binary does not — this will crash on launch"
        exit 1
    fi
    DYLIB_TEAM=$(codesign -dvvv "$DYLIB" 2>&1 | grep "TeamIdentifier=" | head -1)
    BINARY_TEAM=$(codesign -dvvv "$APP_PATH/Contents/MacOS/$APP_NAME" 2>&1 | grep "TeamIdentifier=" | head -1)
    if [ "$DYLIB_TEAM" != "$BINARY_TEAM" ]; then
        echo "FATAL: Team ID mismatch between binary ($BINARY_TEAM) and dylib ($DYLIB_TEAM)"
        exit 1
    fi
fi

echo ""
echo "Done: fork built $SHORT_COMMIT ($BUILD_DATE)"
echo "Launch: open \"$APP_PATH\""
