param(
    [string]$TargetDir = "target\debug"
)

$ErrorActionPreference = "Stop"
$root = Resolve-Path (Join-Path $PSScriptRoot "..\..")

function Find-Ndk {
    foreach ($candidate in @($env:ANDROID_NDK_ROOT, $env:ANDROID_NDK_HOME)) {
        if ($candidate -and (Test-Path $candidate)) { return $candidate }
    }
    $sdkNdk = Join-Path $env:LOCALAPPDATA "Android\Sdk\ndk"
    if (Test-Path $sdkNdk) {
        $newest = Get-ChildItem $sdkNdk -Directory |
            Where-Object { $_.Name -as [version] } |
            Sort-Object { [version]$_.Name } -Descending |
            Select-Object -First 1
        if ($newest) { return $newest.FullName }
    }
    throw "Android NDK not found: set ANDROID_NDK_ROOT"
}

$ndk = Find-Ndk
$bin = Join-Path $ndk "toolchains\llvm\prebuilt\windows-x86_64\bin"
$clang = Join-Path $bin "clang.exe"
if (-not (Test-Path $clang)) { throw "clang not found in $bin" }
Write-Host "NDK: $ndk"

$target = "--target=aarch64-linux-android24"
$env:CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = $clang
$env:CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS = "-C link-arg=$target -C link-arg=-static-libstdc++ -C link-arg=-lc++abi"
$env:CC_aarch64_linux_android = $clang
$env:CXX_aarch64_linux_android = Join-Path $bin "clang++.exe"
$env:CFLAGS_aarch64_linux_android = $target
$env:CXXFLAGS_aarch64_linux_android = $target
$env:AR_aarch64_linux_android = Join-Path $bin "llvm-ar.exe"

Push-Location $root
try {
    cargo build --release --target aarch64-linux-android --target-dir $TargetDir
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
} finally {
    Pop-Location
}

$so = Join-Path $root "$TargetDir\aarch64-linux-android\release\libAgnesPlugin.so"
$symbols = & (Join-Path $bin "llvm-readelf.exe") --dyn-syms --wide $so
if (-not ($symbols | Select-String -Pattern "\bJNI_OnLoad$" -Quiet)) {
    throw "JNI_OnLoad is not exported by $so"
}
$stream = [System.IO.File]::OpenRead($so)
try {
    $hash = -join ([System.Security.Cryptography.SHA256]::Create().ComputeHash($stream) | ForEach-Object { $_.ToString("x2") })
} finally {
    $stream.Dispose()
}
$size = (Get-Item $so).Length
Write-Host "Built $so ($size bytes), exports JNI_OnLoad"
Write-Host "SHA-256 $hash"
Write-Host "Install it in the APK as lib/arm64-v8a/libmain.so, with the game's own libmain.so renamed libmain_orig.so."
