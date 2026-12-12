$ErrorActionPreference = "Stop"
$env:ANDROID_NDK_HOME = "$env:LOCALAPPDATA\Android\Sdk\ndk\27.1.12297006"
cargo ndk -P 26 -t arm64-v8a -t x86_64 -o "$PSScriptRoot\app\src\main\jniLibs" --manifest-path "$PSScriptRoot\rust\Cargo.toml" build --release
