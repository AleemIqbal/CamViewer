#!/usr/bin/env bash
# Build and sign CamViewer.apk. Run from this folder.
set -euo pipefail
source tools/env.sh
SDK="$HOME/android-sdk"; BT="$SDK/build-tools/android-16"
if [[ ! -f "$BT/lib/apksigner.jar" ]]; then BT="$SDK/build-tools/36.0.0"; fi
export ANDROID_HOME="$(cygpath -m "$SDK")"
export GRADLE_USER_HOME="$(cygpath -am target/gradle-cache)"
W="$(cygpath -m "$NDK_BIN")"; O=target/apk
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$W/aarch64-linux-android26-clang.cmd"
export CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER="$W/armv7a-linux-androideabi26-clang.cmd"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-Clink-arg=-Wl,-z,max-page-size=16384"
cargo build --release --lib --target aarch64-linux-android --target armv7-linux-androideabi --target-dir target/android
mkdir -p "$O"
# Google Identity ships as an Android library with its own manifest and resources.
if [[ ! -f target/gradle-9.1.0/bin/gradle ]]; then
  curl -fsSL --retry 2 https://downloads.gradle.org/distributions/gradle-9.1.0-bin.zip -o target/gradle-9.1.0-bin.zip
  echo "a17ddd85a26b6a7f5ddb71ff8b05fc5104c0202c6e64782429790c933686c806  target/gradle-9.1.0-bin.zip" | sha256sum --check
  python -m zipfile -e target/gradle-9.1.0-bin.zip target/
fi
target/gradle-9.1.0/bin/gradle.bat -p android --max-workers 4 --console=plain assembleRelease
cp target/android-ui/outputs/apk/release/*-unsigned.apk "$O/base.apk"
python - "$O" <<'P'
import sys, zipfile
o = sys.argv[1]
with zipfile.ZipFile(o + "/base.apk", "a") as z:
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
