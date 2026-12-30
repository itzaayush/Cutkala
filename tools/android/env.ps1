# Dot-source this to compile Cutkala for Android on Windows:
#   . .\tools\android\env.ps1
#   cargo check --target aarch64-linux-android -p filmcraft-ui-egui
# $env:ANDROID_NDK_ROOT names the unpacked NDK (r29). The .apk itself is built by GitHub
# (.github/workflows/android.yml), which has the Java tools this does not need.
if (-not $env:ANDROID_NDK_ROOT) { throw 'set $env:ANDROID_NDK_ROOT to the folder of the Android NDK' }
$bin = Join-Path $env:ANDROID_NDK_ROOT 'toolchains\llvm\prebuilt\windows-x86_64\bin'
if (-not (Test-Path $bin)) { throw "no compiler in $bin" }
foreach ($t in 'aarch64-linux-android', 'x86_64-linux-android') {
  $u = $t.Replace('-', '_')
  Set-Item "env:CC_$u" (Join-Path $bin 'clang.exe')
  Set-Item "env:CXX_$u" (Join-Path $bin 'clang++.exe')
  Set-Item "env:AR_$u" (Join-Path $bin 'llvm-ar.exe')
  Set-Item "env:CFLAGS_$u" "--target=${t}33"
  Set-Item "env:CXXFLAGS_$u" "--target=${t}33"
  $v = $u.ToUpper()
  Set-Item "env:CARGO_TARGET_${v}_LINKER" (Join-Path $bin 'clang.exe')
  # 16 KB pages: newer Android devices load nothing else
  Set-Item "env:CARGO_TARGET_${v}_RUSTFLAGS" "-C link-arg=--target=${t}33 -C link-arg=-Wl,-z,max-page-size=16384"
}