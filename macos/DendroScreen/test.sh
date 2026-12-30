#!/bin/sh
set -eu
cd "$(dirname "$0")"
umask 077
mkdir -p Build
xcrun swiftc -swift-version 5 -parse-as-library -target arm64-apple-macosx14.0 -warnings-as-errors \
    Sources/Sizing.swift Sources/Transport.swift Sources/Input.swift Sources/AdaptiveBitrate.swift Sources/Video.swift Sources/OrderedH264.swift Sources/Packing.swift Tests/ScreenTests.swift -o Build/ScreenTests
Build/ScreenTests
