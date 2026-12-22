#!/usr/bin/env bash
# Build and sign CamViewer.apk. Run from this folder.
set -euo pipefail
source tools/env.sh
SDK="$HOME/android-sdk"; BT="$SDK/build-tools/android-16"; JAR="$SDK/platforms/android-36/android.jar"
export JAVA_HOME="$(ls -d "/c/Program Files/Java/jdk-21"* | head -1)"; export PATH="$JAVA_HOME/bin:$PATH"
W="$(cygpath -m "$NDK_BIN")"; O=target/apk
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$W/aarch64-linux-android26-clang.cmd"
export CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER="$W/armv7a-linux-androideabi26-clang.cmd"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-Clink-arg=-Wl,-z,max-page-size=16384"
cargo build --release --lib --target aarch64-linux-android --target armv7-linux-androideabi --target-dir target/android
rm -rf "$O"; mkdir -p "$O/classes"
"$BT/aapt2" compile --dir android/res -o "$O/res.zip"
"$BT/aapt2" link -I "$JAR" --manifest android/AndroidManifest.xml --java "$O/gen" -o "$O/base.apk" "$O/res.zip"
javac -Xlint:-options -nowarn --release 11 -cp "$(cygpath -m "$JAR")" -d "$O/classes" android/java/com/camviewer/app/*.java "$O"/gen/com/camviewer/app/R.java
java -cp "$(cygpath -m "$BT/lib/d8.jar")" com.android.tools.r8.D8 --release --min-api 26 --lib "$(cygpath -m "$JAR")" --output "$O" "$O"/classes/com/camviewer/app/*.class
python - "$O" <<'P'
import sys, zipfile
o = sys.argv[1]
with zipfile.ZipFile(o + "/base.apk", "a") as z:
    z.write(o + "/classes.dex", "classes.dex", zipfile.ZIP_DEFLATED)
    for abi, target in (("arm64-v8a", "aarch64-linux-android"), ("armeabi-v7a", "armv7-linux-androideabi")):
        z.write(f"target/android/{target}/release/libcamviewer.so", f"lib/{abi}/libcamviewer.so", zipfile.ZIP_STORED)
P
"$BT/zipalign" -f -P 16 4 "$O/base.apk" "$O/aligned.apk"
# Updates install over the old app only when signed with this same key. Keep both files, and keep them private.
if [ ! -f android/signing.keystore ]; then
  python -c "import secrets; print(secrets.token_urlsafe(24), end='')" > android/signing.pass
  "$(ls "/c/Program Files/Java/"*/bin/keytool.exe | head -1)" -genkeypair -keystore android/signing.keystore -storepass:file android/signing.pass \
    -alias camviewer -keyalg RSA -keysize 3072 -validity 10000 -dname "CN=CamViewer"
fi
java -jar "$(cygpath -m "$BT/lib/apksigner.jar")" sign --ks android/signing.keystore --ks-pass file:android/signing.pass --out "$O/CamViewer.apk" "$O/aligned.apk"
java -jar "$(cygpath -m "$BT/lib/apksigner.jar")" verify --print-certs "$O/CamViewer.apk" | head -2
ls -la "$O/CamViewer.apk"
