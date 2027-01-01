#!/usr/bin/env bash
# Builds DownDelta for Android without Gradle. Works on Linux and in Git Bash.
#   ANDROID_HOME  SDK with platforms/android-35, build-tools/35.0.1 and an NDK
#   JAVA_HOME     JDK 17
#   KEYSTORE, KEYSTORE_PASS   signing key; a throwaway debug key if unset
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=target/android; BT=$(ls -d "$ANDROID_HOME"/build-tools/* | tail -1)
NDK=${ANDROID_NDK_HOME:-$(ls -d "$ANDROID_HOME"/ndk/* | tail -1)}
JAR=$ANDROID_HOME/platforms/android-35/android.jar
LLVM=$(ls -d "$NDK"/toolchains/llvm/prebuilt/*/bin); EXE=; CMD=
case "$LLVM" in *windows*) EXE=.exe; CMD=.cmd;; esac
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
IFS=. read -r a b c <<< "$VERSION"; CODE=$((a * 10000 + b * 100 + c))
rm -rf "$OUT"; mkdir -p "$OUT"/{gen,classes,apk,dex,assets}

for t in ${TARGETS:-aarch64-linux-android armv7-linux-androideabi x86_64-linux-android}; do
  case $t in aarch64*) abi=arm64-v8a;; armv7*) abi=armeabi-v7a;; *) abi=x86_64;; esac
  clang=$LLVM/${t/armv7-/armv7a-}24-clang; u=${t//-/_}; U=$(echo "$u" | tr a-z A-Z)
  export "CC_$u=$clang$CMD" "AR_$u=$LLVM/llvm-ar$EXE" "CARGO_TARGET_${U}_LINKER=$clang$CMD"
  # 16 KB pages are needed by newer phones; the remap keeps build paths out.
  export "CARGO_TARGET_${U}_RUSTFLAGS=-Clink-arg=-Wl,-z,max-page-size=16384 --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo --remap-path-prefix=$(cygpath -w "${CARGO_HOME:-$HOME/.cargo}" 2>/dev/null || echo /none)=cargo"
  cargo rustc --release --locked --lib --crate-type cdylib --target "$t"
  mkdir -p "$OUT/apk/lib/$abi"; cp "target/$t/release/libdowndelta.so" "$OUT/apk/lib/$abi/"
done

cp assets/InstrumentSans-*.ttf assets/OFL.txt assets/liquid.frag assets/webgl-noise-LICENSE.txt "$OUT/assets/"
"$BT/aapt2$EXE" compile --dir android/res -o "$OUT/res.zip"
"$BT/aapt2$EXE" link -o "$OUT/base.apk" -I "$JAR" --manifest android/AndroidManifest.xml -A "$OUT/assets" \
  --java "$OUT/gen" --custom-package app.netfuse --min-sdk-version 24 --target-sdk-version 34 \
  --version-code "$CODE" --version-name "$VERSION" "$OUT/res.zip"
"$JAVA_HOME/bin/javac$EXE" -encoding UTF-8 -nowarn -Xlint:-options --release 11 -classpath "$JAR" -d "$OUT/classes" \
  $(find android/src "$OUT/gen" -name '*.java') 2>&1 | { grep -v '^Note:' || true; }
"$JAVA_HOME/bin/java$EXE" -cp "$BT/lib/d8.jar" com.android.tools.r8.D8 --release --min-api 24 --lib "$JAR" \
  --output "$OUT/dex" $(find "$OUT/classes" -name '*.class')
cp "$OUT/dex/classes.dex" "$OUT/apk/"
# Libraries are stored uncompressed so Android can load them in place.
"$JAVA_HOME/bin/jar$EXE" --update --file "$OUT/base.apk" --no-manifest -0 -C "$OUT/apk" .
"$BT/zipalign$EXE" -f -P 16 4 "$OUT/base.apk" "$OUT/aligned.apk"
if [ -z "${KEYSTORE:-}" ]; then
  KEYSTORE=$OUT/debug.jks KEYSTORE_PASS=android
  "$JAVA_HOME/bin/keytool$EXE" -genkeypair -keystore "$KEYSTORE" -storepass android -alias netfuse -keyalg RSA -keysize 2048 -validity 10000 -dname CN=Debug
fi
export KEYSTORE_PASS
"$JAVA_HOME/bin/java$EXE" -jar "$BT/lib/apksigner.jar" sign --ks "$KEYSTORE" --ks-pass env:KEYSTORE_PASS --out "$OUT/downdelta.apk" "$OUT/aligned.apk"
"$JAVA_HOME/bin/java$EXE" -jar "$BT/lib/apksigner.jar" verify --min-sdk-version 24 "$OUT/downdelta.apk"
ls -l "$OUT/downdelta.apk"
