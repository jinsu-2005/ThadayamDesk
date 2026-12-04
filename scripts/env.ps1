# ThadayamDesk Workspace Environment Initializer (Windows)
# Keeps all toolchains, caches, PostgreSQL, and build artifacts strictly inside d:\ThadayamDesk\.tools
param(
    [string]$WorktreeName = "main",
    [string]$DatabaseName = "thadayam_main",
    [int]$CargoBuildJobs = 4
)

$RepoRoot = "d:\ThadayamDesk"
$ToolsRoot = "$RepoRoot\.tools"
$Splat = "$ToolsRoot\xwin\splat"
$PgBin = "$ToolsRoot\postgres\postgresql-17.12.0-x86_64-pc-windows-msvc\bin"
$PnpmBin = "$ToolsRoot\pnpm\node_modules\.bin"
$MinGwBin = "C:\GCC\mingw64\bin"

# Prepend local project tools to PATH (idempotent)
$pathsToAdd = @($PnpmBin, $PgBin, $MinGwBin)
foreach ($p in $pathsToAdd) {
    if ((Test-Path $p) -and ($env:PATH -notlike "*$p*")) {
        $env:PATH = "$p;$env:PATH"
    }
}

# Shared caches strictly inside workspace
$env:PNPM_STORE_DIR = "$ToolsRoot\pnpm-store"
$env:npm_config_cache = "$ToolsRoot\npm-cache"
$env:CARGO_HOME = "$ToolsRoot\cargo"
$env:CARGO_TARGET_DIR = "$ToolsRoot\targets\$WorktreeName"
$env:CARGO_BUILD_JOBS = "$CargoBuildJobs"
$env:PLAYWRIGHT_BROWSERS_PATH = "$ToolsRoot\pw-browsers"

# Native x86_64-pc-windows-msvc compilation via xwin + LLVM lld-link (no global Visual Studio required)
$CrtLib = "$Splat\crt\lib\x64"
$UmLib = "$Splat\sdk\lib\um\x64"
$UcrtLib = "$Splat\sdk\lib\ucrt\x64"
$CrtInc = "$Splat\crt\include"
$UcrtInc = "$Splat\sdk\include\ucrt"
$UmInc = "$Splat\sdk\include\um"
$SharedInc = "$Splat\sdk\include\shared"

$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = "lld-link"
$env:CC_x86_64_pc_windows_msvc = "clang-cl"
$env:CXX_x86_64_pc_windows_msvc = "clang-cl"
$env:AR_x86_64_pc_windows_msvc = "llvm-lib"
$env:RC = "llvm-rc"
$env:LIB = "$CrtLib;$UmLib;$UcrtLib"
$env:INCLUDE = "$CrtInc;$UcrtInc;$UmInc;$SharedInc"
$env:CFLAGS_x86_64_pc_windows_msvc = "/imsvc$CrtInc /imsvc$UcrtInc /imsvc$UmInc /imsvc$SharedInc"
$env:CXXFLAGS_x86_64_pc_windows_msvc = "/imsvc$CrtInc /imsvc$UcrtInc /imsvc$UmInc /imsvc$SharedInc"
$env:RUSTFLAGS = "-L native=$CrtLib -L native=$UmLib -L native=$UcrtLib -C link-arg=/ignore:4099"

# Localhost-only PostgreSQL connection string
$env:DATABASE_URL = "postgres://postgres:thadayam_local_dev@127.0.0.1:5432/$DatabaseName"
$env:PGPASSWORD = "thadayam_local_dev"
$env:THADAYAM_LLM_PROVIDER = "mock"
$env:THADAYAM_RUNTIME_DIR = "$RepoRoot\runtime-data\$WorktreeName"
