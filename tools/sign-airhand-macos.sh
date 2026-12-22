#!/bin/bash
set -euo pipefail
app=${1:?Pass the built Airhand.app path}
fp=AE128ACAEF30A13283626CA50A1EA5E86FA7FF06
id=app.airhand.client
test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$app/Contents/Info.plist")" = "$id"
rule="identifier \"$id\" and certificate leaf = H\"$fp\""
codesign --force --sign "$fp" --preserve-metadata=entitlements,identifier --timestamp=none -r="designated => $rule" "$app"
codesign --verify --deep --strict -R="$rule" "$app"
codesign -dr- "$app"
