#!/bin/sh
# Builds the phone-side program that vioptra embeds. Needs a JDK (17+) and the Android SDK packages
# platforms;android-36 and build-tools;36.0.0, in $ANDROID_HOME or ../.android-sdk.
set -e
cd "$(dirname "$0")"
sdk="${ANDROID_HOME:-../.android-sdk}"
jar=$(ls "$sdk"/platforms/android-36*/android.jar | tail -1)
d8=$(ls "$sdk"/build-tools/*/lib/d8.jar | tail -1)
rm -rf build && mkdir -p build/classes
javac -nowarn --release 11 -encoding UTF-8 -cp "$jar" -d build/classes src/vioptra/*.java
java -cp "$d8" com.android.tools.r8.D8 --release --min-api 31 --lib "$jar" --output build/vioptra-server.jar build/classes/vioptra/*.class
ls -l build/vioptra-server.jar
