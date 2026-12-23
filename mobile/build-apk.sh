#!/bin/sh
# Builds the APK, not yet signed: sign-apk.sh does that apart, so that nothing that runs while
# building (dependencies' build scripts) ever sees the key. Runs in the image of
# docker/mobile.Dockerfile with mobile/ as the current directory.
#
#   VERSION=v1.2.3 sh build-apk.sh OUT-unsigned.apk
#
# ABI=x86_64 builds for the emulator instead of phones (arm64-v8a).
# No Gradle: cargo builds the library, javac and d8 the few Java classes, aapt2 the resources.
set -eu
out=${1:?usage: build-apk.sh OUT.apk}
: "${VERSION:?}"
abi=${ABI:-arm64-v8a}
api=28 target=36
case $abi in
arm64-v8a) triple=aarch64-linux-android ;;
x86_64) triple=x86_64-linux-android ;;
*) echo "unknown ABI $abi" >&2; exit 2 ;;
esac

# v1.2.3 or v1.2.3-rc1 -> 1002003; Android installs only versions with a higher code
name=${VERSION#v}
code=$(printf '%s\n' "$name" | sed -n 's/^\([0-9]\{1,3\}\)\.\([0-9]\{1,3\}\)\.\([0-9]\{1,3\}\)\([-+.].*\)\{0,1\}$/\1 \2 \3/p' |
	awk '{ print $1 * 1000000 + $2 * 1000 + $3 }')
[ -n "$code" ] && [ "$code" -gt 0 ] || { echo "VERSION must look like v1.2.3, not $VERSION" >&2; exit 1; }

tools=$ANDROID_HOME/build-tools/36.0.0
jar=$ANDROID_HOME/platforms/android-36/android.jar
bin=$ANDROID_NDK_ROOT/toolchains/llvm/prebuilt/linux-x86_64/bin
up=$(printf '%s' "$triple" | tr 'a-z-' 'A-Z_')
low=$(printf '%s' "$triple" | tr - _)
export "CC_$low=$bin/$triple$api-clang" "CXX_$low=$bin/$triple$api-clang++" "AR_$low=$bin/llvm-ar"
export "CARGO_TARGET_${up}_LINKER=$bin/$triple$api-clang"
# phones with 16 KB memory pages load only libraries aligned to that; and a symbol nothing provides
# must fail here, not when the app starts (Skia comes compiled, with an NDK at least as new as it needs)
export "CARGO_TARGET_${up}_RUSTFLAGS=-Clink-arg=-Wl,-z,max-page-size=16384 -Clink-arg=-Wl,--no-undefined"
export APP_VERSION="$name"
cargo build --release --locked -p whitepaper-mobile --lib --target "$triple"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/classes" "$work/apk/lib/$abi"
"$tools/aapt2" compile --dir app/android/res -o "$work/res.zip"
"$tools/aapt2" link -I "$jar" --manifest app/android/AndroidManifest.xml --java "$work/gen" \
	--min-sdk-version $api --target-sdk-version $target --version-code "$code" --version-name "$name" \
	-o "$work/base.apk" "$work/res.zip"
javac -nowarn -Xlint:-options -source 11 -target 11 -encoding UTF-8 -classpath "$jar" \
	-d "$work/classes" app/android/java/at/linuxio/whitepaper/*.java $(find "$work/gen" -name '*.java')
"$tools/d8" --release --min-api $api --lib "$jar" --output "$work/apk" $(find "$work/classes" -name '*.class')
cp "$CARGO_TARGET_DIR/$triple/release/libwhitepaper_app.so" "$PDFIUM_DIR/$abi/libpdfium.so" "$work/apk/lib/$abi/"
chmod 644 "$work/apk/lib/$abi/"*
# fixed times, so that the same source gives the same file; libraries stay uncompressed and are loaded from the APK
find "$work/apk" -exec touch -d 2020-01-01T00:00:00Z {} +
(cd "$work/apk" && zip -qX "$work/base.apk" classes.dex && zip -qX0 "$work/base.apk" lib/$abi/*.so)
"$tools/zipalign" -P 16 4 "$work/base.apk" "$work/aligned.apk"
"$tools/zipalign" -c -P 16 4 "$work/aligned.apk"
cp "$work/aligned.apk" "$out"
echo "$out: whitepaper $name ($code), $abi, $(du -h "$out" | cut -f1)" >&2
