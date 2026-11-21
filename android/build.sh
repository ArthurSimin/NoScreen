#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "$0")"
sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}"
tools="$sdk/build-tools/35.0.0"
platform="$sdk/platforms/android-35/android.jar"
if [[ ! -x "$tools/aapt2" || ! -f "$platform" ]]; then
    printf '%s\n' 'Install Android SDK platforms;android-35 and build-tools;35.0.0.' >&2
    exit 1
fi

rm -rf -- build/generated build/classes build/dex
mkdir -p build/{generated,classes,dex}
"$tools/aapt2" compile --dir res -o build/res.zip
"$tools/aapt2" link -I "$platform" --manifest AndroidManifest.xml \
    --java build/generated -o build/base.apk build/res.zip
mapfile -t sources < <(find src build/generated -name '*.java')
"${JAVA_HOME:+$JAVA_HOME/bin/}javac" --release 8 -classpath "$platform" -d build/classes "${sources[@]}"
mapfile -t classes < <(find build/classes -name '*.class')
"$tools/d8" --min-api 23 --lib "$platform" --output build/dex "${classes[@]}"
"${JAVA_HOME:+$JAVA_HOME/bin/}jar" uf build/base.apk -C build/dex classes.dex
"$tools/zipalign" -f 4 build/base.apk build/aligned.apk
if [[ ! -f build/debug.keystore ]]; then
    "${JAVA_HOME:+$JAVA_HOME/bin/}keytool" -genkeypair -keystore build/debug.keystore -storepass android -keypass android \
        -alias androiddebugkey -keyalg RSA -keysize 2048 -validity 10000 \
        -dname 'CN=NoScreen Debug' >/dev/null 2>&1
fi
"$tools/apksigner" sign --ks build/debug.keystore --ks-pass pass:android \
    --out build/NoScreen.apk build/aligned.apk
"$tools/apksigner" verify build/NoScreen.apk
printf '%s\n' "$PWD/build/NoScreen.apk"
