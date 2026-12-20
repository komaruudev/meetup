# Run in a VS x64 developer PowerShell with CMake, Ninja, Vulkan SDK and
# the matching CUDA toolkit on PATH. This builds the same native vendor sources
# Cargo selected; TRANSCRIBE_DIR can reuse the resulting dynamic install tree.
[CmdletBinding()]
param([string]$CudaToolkit = $env:CUDA_PATH, [ValidateRange(1,32)][int]$Jobs = 4,
      [string]$CudaArchitectures = '75', [string]$Ninja = 'ninja')
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Push-Location (Join-Path $root 'src-tauri')
try {
    if (!$CudaToolkit -or !(Test-Path -LiteralPath (Join-Path $CudaToolkit 'bin/nvcc.exe'))) {
        throw 'Pass -CudaToolkit with a complete NVIDIA CUDA toolkit'
    }
    $cargoJson = cargo metadata --format-version 1 --locked
    if ($LASTEXITCODE) { throw 'cargo metadata failed' }
    $meta = $cargoJson | ConvertFrom-Json
    $sys = @($meta.packages | Where-Object name -eq 'transcribe-cpp-sys')
    if ($sys.Count -ne 1) { throw 'Expected exactly one transcribe-cpp-sys source' }
    $src = Split-Path -Parent $sys[0].manifest_path
    $out = Join-Path (Get-Location) 'target/native-dynamic'
    $build = Join-Path $out 'build'
    $install = Join-Path $out 'install'
    $ninjaExe = (Get-Command $Ninja -ErrorAction Stop).Source
    $env:PATH = (Join-Path $CudaToolkit 'bin') + ';' + $env:PATH
    cmake -S $src -B $build -G Ninja "-DCMAKE_MAKE_PROGRAM=$ninjaExe" `
      "-DCMAKE_INSTALL_PREFIX=$install" -DCMAKE_BUILD_TYPE=Release '-DCMAKE_POLICY_VERSION_MINIMUM=3.5' `
      -DTRANSCRIBE_INSTALL=ON -DTRANSCRIBE_BUILD_TESTS=OFF -DTRANSCRIBE_BUILD_EXAMPLES=OFF `
      -DTRANSCRIBE_BUILD_TOOLS=OFF -DTRANSCRIBE_BUILD_SHARED=ON -DTRANSCRIBE_GGML_BACKEND_DL=ON `
      -DGGML_CPU_ALL_VARIANTS=ON -DTRANSCRIBE_X86_CONSERVATIVE=ON -DTRANSCRIBE_USE_OPENMP=OFF `
      -DTRANSCRIBE_USE_SYSTEM_BLAS=OFF -DTRANSCRIBE_VULKAN=ON -DTRANSCRIBE_CUDA=ON `
      "-DCUDAToolkit_ROOT=$CudaToolkit" "-DCMAKE_CUDA_COMPILER=$CudaToolkit/bin/nvcc.exe" `
      "-DCMAKE_CUDA_ARCHITECTURES=$CudaArchitectures"
    if ($LASTEXITCODE) { throw 'Native configuration failed' }
    cmake --build $build --target install --config Release --parallel $Jobs
    if ($LASTEXITCODE) { throw 'Native build or install failed' }
    Write-Output "TRANSCRIBE_DIR=$install"
} finally { Pop-Location }
