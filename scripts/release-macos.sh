#!/bin/sh
# Makes the disk image other people install the app from, for Apple silicon.
#
#   scripts/release-macos.sh              makes and checks the disk image
#   scripts/release-macos.sh --publish    and puts it on GitHub, as the release
#                                         of the version in Cargo.toml
#
# Before a release, set the version in Cargo.toml, write what is new in
# CHANGELOG.md, commit, and push the tag v<version>. The image is only made
# from the sources that have the tag, and the release has the notes from there.
#
# Needs, on this Mac:
#   - a "Developer ID Application" certificate in the keychain
#   - the brand library, for the icon (see bundle-macos.sh)
#   - the sign-in for Apple's notary service, saved once with
#       xcrun notarytool store-credentials kotoba-notary
#   - for --publish, the GitHub CLI, signed in
#
# Without the sign-in for the notary, --unnotarized makes an image to try the
# packaging with. It cannot be published.
set -eu

PUBLISH=false
NOTARIZE=true
for argument in "$@"; do
    case "$argument" in
        --publish) PUBLISH=true ;;
        --unnotarized) NOTARIZE=false ;;
        *) echo "unknown option: $argument" >&2; exit 2 ;;
    esac
done

fail() {
    echo "$1" >&2
    exit 1
}

cd "$(dirname "$0")/.."
ROOT=$(pwd)
NAME="ことばノート"
APP="$ROOT/target/bundle/$NAME.app"
PROFILE="kotoba-notary"
BRAND="${KOTOBA_BRAND:-$ROOT/../kotoba-brand}/final/logo/note"

VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
[ -n "$VERSION" ] || fail "no version in Cargo.toml"
TAG="v$VERSION"
# A name in Latin letters, because GitHub drops others from file names.
IMAGE="$ROOT/target/release-macos/KotobaNote-$VERSION-arm64.dmg"

# Everything that can be missing is looked for before the long build.
[ "$PUBLISH" = false ] || [ "$NOTARIZE" = true ] || fail "Only a notarized image can be published."
[ "$(uname -m)" = arm64 ] || fail "The image is for Apple silicon and is made on it."
git rev-parse --verify --quiet "refs/tags/$TAG" >/dev/null || fail "There is no tag $TAG."
git diff --quiet "$TAG" -- crates locales packaging docs/design/tokens.json Cargo.toml Cargo.lock \
    rust-toolchain.toml || fail "The sources are not those of $TAG."
[ -z "$(git ls-files --others --exclude-standard crates locales)" ] ||
    fail "There are new files that $TAG does not have."
[ -f "$BRAND/AppIcon-1024.png" ] && [ -f "$BRAND/AppIcon-small-1024.png" ] ||
    fail "The icon is not at $BRAND."
IDENTITY=$(security find-identity -v -p codesigning |
    sed -n 's/^ *[0-9]*) \([0-9A-F]*\) "Developer ID Application: .*/\1/p' | head -n 1)
[ -n "$IDENTITY" ] || fail "There is no Developer ID Application certificate in the keychain."
if [ "$NOTARIZE" = true ]; then
    xcrun notarytool history --keychain-profile "$PROFILE" >/dev/null ||
        fail "The sign-in for the notary is missing: xcrun notarytool store-credentials $PROFILE"
fi
# What the changelog has under the heading of this version. Each paragraph is
# put on one line, because GitHub shows every line break of a release.
notes() {
    git show "$TAG:CHANGELOG.md" | awk -v heading="## $VERSION " '
        function flush() { if (text != "") print text; text = "" }
        /^## / { flush(); on = index($0, heading) == 1; next }
        !on { next }
        /^$/ { flush(); if (begun) print; next }
        /^(- |#)/ { flush() }
        { sub(/^ +/, ""); text = text == "" ? $0 : text " " $0; begun = 1 }
        END { flush() }'
}
if [ "$PUBLISH" = true ]; then
    [ -n "$(notes)" ] || fail "CHANGELOG.md has nothing about $VERSION."
    [ "$(git ls-remote origin "refs/tags/$TAG^{}" | cut -f 1)" = "$(git rev-parse "$TAG^{commit}")" ] ||
        fail "The tag $TAG is not on GitHub, or is another one there."
    ! gh release view "$TAG" >/dev/null 2>&1 || fail "$TAG is released already."
fi

scripts/bundle-macos.sh

WORK=$(mktemp -d)
trap '/bin/rm -rf "$WORK"' EXIT

# Waits for the answer. The log says what was wrong when it is not accepted.
notarize() {
    echo "Waiting for Apple to check $(basename "$1")" >&2
    xcrun notarytool submit "$1" --keychain-profile "$PROFILE" --wait \
        --output-format json > "$WORK/answer.json" || true
    if [ "$(plutil -extract status raw "$WORK/answer.json" 2>/dev/null)" != Accepted ]; then
        cat "$WORK/answer.json" >&2
        id=$(plutil -extract id raw "$WORK/answer.json" 2>/dev/null) &&
            xcrun notarytool log "$id" --keychain-profile "$PROFILE" >&2
        fail "Apple did not accept it."
    fi
}

codesign --force --options runtime --timestamp --sign "$IDENTITY" "$APP"
codesign --verify --strict "$APP"
if [ "$NOTARIZE" = true ]; then
    # The app carries its own ticket, so that it opens without a network once
    # it is out of the image.
    ditto -c -k --keepParent "$APP" "$WORK/app.zip"
    notarize "$WORK/app.zip"
    xcrun stapler staple -q "$APP"
fi

mkdir "$WORK/image"
ditto "$APP" "$WORK/image/$NAME.app"
ln -s /Applications "$WORK/image/Applications"
mkdir -p "$(dirname "$IMAGE")"
/bin/rm -f "$IMAGE" "$IMAGE.sha256"
hdiutil create -quiet -volname "$NAME $VERSION" -srcfolder "$WORK/image" -fs HFS+ \
    -format UDZO "$IMAGE"
codesign --timestamp --sign "$IDENTITY" "$IMAGE"
if [ "$NOTARIZE" = true ]; then
    notarize "$IMAGE"
    xcrun stapler staple -q "$IMAGE"
    # What a Mac that has never seen the app will decide.
    spctl --assess --type open --context context:primary-signature "$IMAGE"
    spctl --assess --type execute "$APP"
fi
(cd "$(dirname "$IMAGE")" && shasum -a 256 "$(basename "$IMAGE")" > "$IMAGE.sha256")
echo "Made $IMAGE" >&2

if [ "$PUBLISH" = true ]; then
    notes > "$WORK/notes.md"
    gh release create "$TAG" "$IMAGE" "$IMAGE.sha256" --verify-tag \
        --title "$NAME $VERSION" --notes-file "$WORK/notes.md"
fi
