#!/bin/sh
# Makes the macOS app.
#
#   scripts/bundle-macos.sh             makes target/bundle/ことばノート.app
#   scripts/bundle-macos.sh --install   and puts it in /Applications, in place
#                                       of an older one
#
# The icon comes from the private brand library when it is next to this
# repository (or at KOTOBA_BRAND). Without it the app gets a plain one.
#
# The app is signed for this machine only, and another Mac refuses it.
# release-macos.sh makes the one for other people.
set -eu

INSTALL=false
for argument in "$@"; do
    case "$argument" in
        --install) INSTALL=true ;;
        *) echo "unknown option: $argument" >&2; exit 2 ;;
    esac
done

cd "$(dirname "$0")/.."
ROOT=$(pwd)
NAME="ことばノート"
IDENTIFIER="com.wangpeifeng.kotoba.note"
APP="$ROOT/target/bundle/$NAME.app"
INSTALLED="/Applications/$NAME.app"
BRAND="${KOTOBA_BRAND:-$ROOT/../kotoba-brand}/final/logo/note"

# rustup from Homebrew is not on the default path.
command -v cargo >/dev/null 2>&1 || PATH="/opt/homebrew/opt/rustup/bin:$PATH"

VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
[ -n "$VERSION" ] || { echo "no version in Cargo.toml" >&2; exit 1; }

echo "Building $VERSION (whole-program optimization, takes minutes)" >&2
cargo build --profile dist -p kotoba-note

# From nothing each time, so that nothing old stays in it.
/bin/rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$ROOT/target/dist/kotoba-note" "$APP/Contents/MacOS/"
# The font itself is in the program.
cp "$ROOT/crates/app/fonts/OFL.txt" "$APP/Contents/Resources/ZenMaruGothic-OFL.txt"

WORK=$(mktemp -d)
trap '/bin/rm -rf "$WORK"' EXIT
if [ -f "$BRAND/AppIcon-1024.png" ] && [ -f "$BRAND/AppIcon-small-1024.png" ]; then
    ICON="$BRAND/AppIcon-1024.png"
    # Drawn with less detail, for the sizes where detail turns to noise.
    SMALL_ICON="$BRAND/AppIcon-small-1024.png"
else
    echo "No brand library at $BRAND: using the placeholder icon" >&2
    sips -s format png "$ROOT/packaging/placeholder-icon.svg" --out "$WORK/icon.png" >/dev/null
    ICON="$WORK/icon.png"
    SMALL_ICON="$ICON"
fi

# Each size in pixels, and the names it has in the icon set.
ICONSET="$WORK/icon.iconset"
mkdir "$ICONSET"
draw() {
    source="$ICON"
    [ "$1" -gt 32 ] || source="$SMALL_ICON"
    sips -z "$1" "$1" "$source" --out "$ICONSET/icon_$2.png" >/dev/null
}
for size in 16 32 128 256 512; do
    draw "$size" "${size}x${size}"
    draw $((size * 2)) "${size}x${size}@2x"
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>$NAME</string>
    <key>CFBundleDisplayName</key>
    <string>$NAME</string>
    <key>CFBundleIdentifier</key>
    <string>$IDENTIFIER</string>
    <key>CFBundleExecutable</key>
    <string>kotoba-note</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$VERSION</string>
    <key>CFBundleVersion</key>
    <string>$VERSION</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleLocalizations</key>
    <array>
        <string>en</string>
        <string>ja</string>
        <string>zh-Hans</string>
        <string>zh-Hant</string>
    </array>
    <key>LSMinimumSystemVersion</key>
    <string>13.0</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.productivity</string>
    <!-- What Finder and the Dock may hand over. The app offers itself and
         does not become the default for anything. -->
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key>
            <string>Text</string>
            <key>CFBundleTypeRole</key>
            <string>Editor</string>
            <key>LSHandlerRank</key>
            <string>Alternate</string>
            <key>LSItemContentTypes</key>
            <array>
                <string>net.daringfireball.markdown</string>
                <string>public.text</string>
            </array>
        </dict>
        <dict>
            <key>CFBundleTypeName</key>
            <string>Folder</string>
            <key>CFBundleTypeRole</key>
            <string>Viewer</string>
            <key>LSHandlerRank</key>
            <string>Alternate</string>
            <key>LSItemContentTypes</key>
            <array>
                <string>public.folder</string>
            </array>
        </dict>
    </array>
    <key>UTImportedTypeDeclarations</key>
    <array>
        <dict>
            <key>UTTypeIdentifier</key>
            <string>net.daringfireball.markdown</string>
            <key>UTTypeDescription</key>
            <string>Markdown</string>
            <key>UTTypeConformsTo</key>
            <array>
                <string>public.plain-text</string>
            </array>
            <key>UTTypeTagSpecification</key>
            <dict>
                <key>public.filename-extension</key>
                <array>
                    <string>md</string>
                    <string>markdown</string>
                    <string>mdx</string>
                </array>
            </dict>
        </dict>
    </array>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSSupportsAutomaticGraphicsSwitching</key>
    <true/>
</dict>
</plist>
PLIST

codesign --force --sign - --identifier "$IDENTIFIER" "$APP" 2>/dev/null
codesign --verify --strict "$APP"
echo "Made $APP" >&2
[ "$INSTALL" = true ] || exit 0

# Replacing the files of a running app crashes it. It is asked to quit, never
# killed, so that it writes what was just typed. A copy that runs from the
# build folder is left alone.
#
# The name is left out of the pattern: macOS may spell its kana differently
# (ば as は and a mark), and then it does not match.
running() {
    pgrep -f "^/Applications/[^/]*/Contents/MacOS/kotoba-note\$" >/dev/null
}
WAS_RUNNING=false
if running; then
    WAS_RUNNING=true
    osascript -e "tell application \"$INSTALLED\" to quit" >/dev/null || true
    waited=0
    while running; do
        if [ "$waited" -ge 50 ]; then
            echo "$NAME is still open, so nothing was installed. Quit it and try again." >&2
            exit 1
        fi
        sleep 0.1
        waited=$((waited + 1))
    done
fi

/bin/rm -rf "$INSTALLED"
cp -R "$APP" /Applications/
codesign --verify --strict "$INSTALLED"
echo "Installed $VERSION at $INSTALLED" >&2
[ "$WAS_RUNNING" = false ] || open "$INSTALLED"
