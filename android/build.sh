#!/bin/sh
# Builds what runs on the phone, both embedded in the PC program: vioptra-server.jar (USB, started
# over ADB) and vioptra.apk (Wi-Fi app). Needs a JDK (17+) and the Android SDK packages
# platforms;android-36 and build-tools;36.0.0, in $ANDROID_HOME or ../.android-sdk.
# DEBUGGABLE=1 makes an app that `adb shell run-as` can look into.
set -e
cd "$(dirname "$0")"
sdk="${ANDROID_HOME:-../.android-sdk}"
jar=$(ls "$sdk"/platforms/android-36*/android.jar | tail -1)
tools=$(ls -d "$sdk"/build-tools/* | tail -1)
r8="java -cp $tools/lib/d8.jar com.android.tools.r8"
rm -rf build && mkdir -p build/usb build/app build/gen build/dex

javac -nowarn --release 11 -encoding UTF-8 -cp "$jar" -d build/usb src/vioptra/*.java
$r8.D8 --release --min-api 31 --lib "$jar" --output build/vioptra-server.jar build/usb/vioptra/*.class

sep=:; if [ -n "$WINDIR" ]; then sep=";"; fi # Java wants the separator of its own system
zxing=libs/zxing-core-3.5.3.jar
if [ ! -f $zxing ]; then
    mkdir -p libs
    curl -sfL -o $zxing https://repo1.maven.org/maven2/com/google/zxing/core/3.5.3/core-3.5.3.jar
fi
echo "8d8064c1636fdaef7189dd9055c7d59950a8940a12f2293956446ec3c109fd82  $zxing" | sha256sum -c --quiet

"$tools/aapt2" compile --dir app/res -o build/res.zip
"$tools/aapt2" link -I "$jar" --manifest app/AndroidManifest.xml --java build/gen --custom-package vioptra \
    --min-sdk-version 31 --target-sdk-version 36 --version-code 4 --version-name 0.4.0 \
    ${DEBUGGABLE:+--debug-mode} --proguard build/keep.pro -o build/plain.apk build/res.zip
javac -nowarn --release 11 -encoding UTF-8 -cp "$jar$sep$zxing" -d build/app \
    src/vioptra/*.java app/src/vioptra/*.java build/gen/vioptra/*.java
(cd build/app && jar cf ../app.jar .)
$r8.R8 --release --min-api 31 --lib "$jar" --pg-conf build/keep.pro --output build/dex build/app.jar $zxing
(cd build/dex && jar uMf ../plain.apk classes.dex)
"$tools/zipalign" -f 4 build/plain.apk build/aligned.apk

# Phones only accept an update signed with the same key, so keep .keys/ safe. It is never committed.
key=../.keys/app.p12
if [ ! -f $key ]; then
    mkdir -p ../.keys
    od -An -N24 -tx1 /dev/urandom | tr -d ' \n' > ../.keys/password
    keytool -genkeypair -keystore $key -storetype PKCS12 -storepass:file ../.keys/password -alias app \
        -keyalg EC -groupname secp256r1 -validity 10000 -dname "CN=Vioptra"
fi
java -jar "$tools/lib/apksigner.jar" sign --ks $key --ks-pass file:../.keys/password --out build/vioptra.apk build/aligned.apk
ls -l build/vioptra-server.jar build/vioptra.apk
