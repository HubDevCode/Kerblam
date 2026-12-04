#!/usr/bin/env bash
# Costruisce l'APK di kerblam! senza Gradle: cargo-ndk per la parte nativa,
# poi aapt2, javac, d8, zipalign e apksigner dell'Android SDK.
#
# Serve: ANDROID_HOME (SDK con build-tools e platforms;android-34),
# ANDROID_NDK_HOME (NDK r26: SDL 2.26 non compila con r28), cargo-ndk, JDK 17.
# Firma: KERBLAM_KEYSTORE, KERBLAM_KEYSTORE_PASS, KERBLAM_KEY_ALIAS; senza,
# la chiave di debug di Android.
#
# Uso: android/build.sh [abi...]   (default: arm64-v8a armeabi-v7a x86_64)
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(dirname "$HERE")"
OUT="$ROOT/target/android"
ABIS=("$@")
[ ${#ABIS[@]} -gt 0 ] || ABIS=(arm64-v8a armeabi-v7a x86_64)
MIN_SDK=24
TARGET_SDK=34

: "${ANDROID_HOME:?imposta ANDROID_HOME}"
: "${ANDROID_NDK_HOME:?imposta ANDROID_NDK_HOME (NDK r26)}"
BT="$ANDROID_HOME/build-tools/$(ls "$ANDROID_HOME/build-tools" | sort -V | tail -1)"
JAR="$ANDROID_HOME/platforms/android-$TARGET_SDK/android.jar"
[ -f "$JAR" ] || { echo "manca $JAR (sdkmanager 'platforms;android-$TARGET_SDK')"; exit 1; }

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
IFS=. read -r MA MI PA <<<"$VERSION"
VERSION_CODE=$((MA * 10000 + MI * 100 + PA))
echo "kerblam! $VERSION ($VERSION_CODE) per ${ABIS[*]}"

rm -rf "$OUT"
mkdir -p "$OUT/apk/lib" "$OUT/classes" "$OUT/gen" "$OUT/dex"

# --- parte nativa -------------------------------------------------------------
# CMake 4 non accetta più il CMakeLists.txt di SDL 2.26 senza questa variabile;
# LDFLAGS: pagine da 16 KB (Android 15+) anche per libSDL2.so.
export CMAKE_POLICY_VERSION_MINIMUM=3.5
export LDFLAGS="-Wl,-z,max-page-size=16384"
export ANDROID_NDK_ROOT="$ANDROID_NDK_HOME"
STRIP="$(ls "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*/bin/llvm-strip | head -1)"
for abi in "${ABIS[@]}"; do
    case "$abi" in
        arm64-v8a) triple=aarch64-linux-android ;;
        armeabi-v7a) triple=armv7-linux-androideabi ;;
        x86_64) triple=x86_64-linux-android ;;
        x86) triple=i686-linux-android ;;
        *) echo "ABI sconosciuta: $abi"; exit 1 ;;
    esac
    # armv7: sdl2-sys non configura CMake per Android (vede "androideabi").
    (
        cd "$ROOT"
        unset SDL2_TOOLCHAIN
        [ "$abi" = armeabi-v7a ] && export SDL2_TOOLCHAIN="$HERE/sdl-armv7.cmake"
        cargo ndk -t "$abi" -P "$MIN_SDK" rustc --lib --release --locked --crate-type cdylib
    )
    mkdir -p "$OUT/apk/lib/$abi"
    rel="$ROOT/target/$triple/release"
    sdl="$rel/libSDL2.so"
    [ -f "$sdl" ] || sdl="$(ls -t "$rel"/build/sdl2-sys-*/out/lib/libSDL2.so | head -1)"
    cp "$rel/libkerblam.so" "$sdl" "$OUT/apk/lib/$abi/"
    "$STRIP" --strip-unneeded "$OUT/apk/lib/$abi/"*.so
done

# --- risorse, Java, dex ---------------------------------------------------------
"$BT/aapt2" compile --dir "$HERE/res" -o "$OUT/res.zip"
"$BT/aapt2" link -I "$JAR" --manifest "$HERE/AndroidManifest.xml" \
    --min-sdk-version "$MIN_SDK" --target-sdk-version "$TARGET_SDK" \
    --version-code "$VERSION_CODE" --version-name "$VERSION" \
    --java "$OUT/gen" -o "$OUT/base.apk" "$OUT/res.zip"
find "$HERE/java" "$OUT/gen" -name '*.java' > "$OUT/sources.txt"
javac -nowarn -encoding UTF-8 --release 11 -classpath "$JAR" -d "$OUT/classes" @"$OUT/sources.txt"
"$BT/d8" --release --min-api "$MIN_SDK" --lib "$JAR" --output "$OUT/dex" \
    $(find "$OUT/classes" -name '*.class')

# --- APK --------------------------------------------------------------------------
cp "$OUT/base.apk" "$OUT/unaligned.apk"
(cd "$OUT/dex" && zip -q "$OUT/unaligned.apk" classes.dex)
# Librerie compresse: Android le estrae all'installazione.
(cd "$OUT/apk" && zip -q -9 -r "$OUT/unaligned.apk" lib)
"$BT/zipalign" -f 4 "$OUT/unaligned.apk" "$OUT/aligned.apk"

APK="$OUT/kerblam-$VERSION.apk"
if [ -n "${KERBLAM_KEYSTORE:-}" ]; then
    "$BT/apksigner" sign --ks "$KERBLAM_KEYSTORE" --ks-pass env:KERBLAM_KEYSTORE_PASS \
        --ks-key-alias "${KERBLAM_KEY_ALIAS:-kerblam}" --out "$APK" "$OUT/aligned.apk"
else
    DEBUG_KS="$HOME/.android/debug.keystore"
    if [ ! -f "$DEBUG_KS" ]; then
        mkdir -p "$(dirname "$DEBUG_KS")"
        keytool -genkeypair -keystore "$DEBUG_KS" -storepass android -keypass android \
            -alias androiddebugkey -dname "CN=Android Debug,O=Android,C=US" \
            -keyalg RSA -keysize 2048 -validity 10000
    fi
    echo "attenzione: firma di debug (KERBLAM_KEYSTORE non impostato)"
    "$BT/apksigner" sign --ks "$DEBUG_KS" --ks-pass pass:android --out "$APK" "$OUT/aligned.apk"
fi
"$BT/apksigner" verify "$APK"
echo "APK: $APK"
