<#
    把 Windows 版打成两个可独立发布的 zip：英文 / 国际版与简体中文版。

        pwsh -File packaging/build-release.ps1

    产物（都在 dist/ 下，`/dist` 已经在 .gitignore 里）：
        dist/litesee-<版本>-<target>/             英文 / 国际版解压目录（litesee.exe）
        dist/litesee-<版本>-<target>.zip
        dist/litesee-zh-<版本>-<target>/          简体中文版解压目录（litesee-zh.exe）
        dist/litesee-zh-<版本>-<target>.zip
        dist/SHA256SUMS.txt                       两个 zip 的校验和（sha256sum -c 格式）

    两个可执行程序共用同一套源码（`src/lib.rs`），功能与可用语言分开：
        litesee.exe      英文 / 国际版：不含公众号 / 知乎文章美化；后续可加其他西方语言
        litesee-zh.exe   简体中文版：完整功能，含源码适配、文章 HTML 导出与公众号 / 知乎阅读主题

    和 packaging/build-app.sh 一样，**版本号只认 Cargo.toml** —— 两处各写一份的话，
    迟早会出现"tag 是 v0.2.0、压缩包名字里还是 0.1.0"这种事。
#>

param(
    # 仓库根目录，默认取脚本所在目录的上一层
    [string]$Root
)

$ErrorActionPreference = 'Stop'
if (-not $Root) { $Root = Split-Path -Parent $PSScriptRoot }
$Root = (Resolve-Path $Root).Path

Push-Location $Root
try {
    # ---------------------------------------------------------------- 版本 / 目标平台
    $version = (Select-String -Path 'Cargo.toml' -Pattern '^version\s*=\s*"([^"]+)"' |
        Select-Object -First 1).Matches[0].Groups[1].Value
    if (-not $version) { throw '读不出 Cargo.toml 里的 version' }

    # 用 host 三连而不是写死一个常量：同一份脚本在别的机器上也要打得出对的名字
    $target = (& rustc -vV | Where-Object { $_ -like 'host:*' }) -replace '^host:\s*', ''
    if (-not $target) { throw 'rustc -vV 里没有 host 行' }

    $editions = @(
        @{
            Slug    = 'litesee'
            Label   = '英文 / 国际版'
            Exe     = 'litesee.exe'
            Readme  = 'README.md'
        },
        @{
            Slug    = 'litesee-zh'
            Label   = '简体中文版'
            Exe     = 'litesee-zh.exe'
            Readme  = 'README.zh-CN.md'
        }
    )

    # ---------------------------------------------------------------- 构建（一次编出两个 exe）
    $exePaths = $editions | ForEach-Object { Join-Path 'target\release' $_.Exe }
    $missing = $exePaths | Where-Object { -not (Test-Path $_) }
    if ($missing) {
        Write-Host '==> 构建 release（litesee + litesee-zh）'
        cargo build --release --locked --bins
        if ($LASTEXITCODE -ne 0) { throw 'cargo build --release --locked --bins 失败' }
    } else {
        Write-Host "==> 复用已存在的 $($exePaths -join '、')（要强制重建就先删掉它们）"
    }
    foreach ($exe in $exePaths) {
        if (-not (Test-Path $exe)) { throw "构建后仍缺 $exe" }
    }

    # ---------------------------------------------------------------- 打包前先验图标
    #
    # 资源管理器读的是 PE 里的图标资源。漏了它，用户拿到的是一个通用图标的 exe，
    # 而 zip 本身完全正常、校验和也对 —— 这种问题只有装到别人机器上才看得出来，
    # 所以在打包这一步就拦下来。两个可执行程序都要检查（build.rs 把同一个图标
    # 资源链接进所有 bin）。
    if (-not ('LiteSee.IconProbe' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

namespace LiteSee {
    public static class IconProbe {
        [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
        static extern int ExtractIconEx(string file, int index, IntPtr[] large, IntPtr[] small, int count);
        public static int Count(string path) => ExtractIconEx(path, -1, null, null, 0);
    }
}
'@
    }

    foreach ($exe in $exePaths) {
        $icons = [LiteSee.IconProbe]::Count((Resolve-Path $exe).Path)
        Write-Host "==> $exe 里的图标资源：$icons 个"
        if ($icons -lt 1) {
            throw "$exe 里没有图标资源 —— build.rs / assets/litesee.rc 没生效？"
        }
    }

    # ---------------------------------------------------------------- 分别组装 + 压缩 + 校验和
    $dist = Join-Path $Root 'dist'
    if (-not (Test-Path $dist)) { New-Item -ItemType Directory -Force -Path $dist | Out-Null }

    $sumLines = @()
    $zips = @()
    foreach ($edition in $editions) {
        $name = "$($edition.Slug)-$version-$target"
        $stage = Join-Path $dist $name
        if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
        New-Item -ItemType Directory -Force -Path $stage | Out-Null

        $exe = Join-Path 'target\release' $edition.Exe
        $files = @($exe, $edition.Readme, 'LICENSE')
        foreach ($file in $files) {
            if (-not (Test-Path $file)) { throw "缺文件：$file" }
            Copy-Item $file -Destination $stage
        }

        # 压缩包是**平铺**的：一个 exe 加对应语言的说明和 LICENSE，多套一层目录只会让人多解一次。
        $zipPath = Join-Path $dist "$name.zip"
        if (Test-Path $zipPath) { Remove-Item $zipPath -Force }
        Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zipPath -CompressionLevel Optimal
        $zips += @{ Path = $zipPath; Name = "$name.zip"; Label = $edition.Label }

        # 格式照抄 coreutils 的 sha256sum：小写十六进制 + 两个空格 + 文件名。
        $hash = (Get-FileHash $zipPath -Algorithm SHA256).Hash.ToLower()
        $sumLines += "$hash  $name.zip"
    }

    # 行尾**必须是 LF**：PowerShell 的 Set-Content 在 Windows 上写 CRLF，而
    # `sha256sum -c` 会把行尾那个 \r 当成文件名的一部分，于是在 Linux/macOS 上
    # 报 "litesee-....zip\r: No such file or directory" —— 一个只有别人会踩到的坑。
    $sums = Join-Path $dist 'SHA256SUMS.txt'
    [System.IO.File]::WriteAllText($sums, (($sumLines -join "`n") + "`n"), [System.Text.Encoding]::ASCII)

    # ---------------------------------------------------------------- 回读压缩包
    # "打包成功了"和"包能解开"是两件事，顺手看一眼里面到底是什么。
    Add-Type -AssemblyName System.IO.Compression.FileSystem -ErrorAction SilentlyContinue
    foreach ($zip in $zips) {
        $archive = [System.IO.Compression.ZipFile]::OpenRead($zip.Path)
        try {
            Write-Host "==> $($zip.Label)：$($zip.Name)"
            foreach ($entry in $archive.Entries | Sort-Object FullName) {
                Write-Host ("    {0,-22} {1,12:N0} 字节" -f $entry.FullName, $entry.Length)
            }
        } finally {
            $archive.Dispose()
        }
    }

    Write-Host ''
    Write-Host "==> 完成：$($zips.Count) 个发布包（$version / $target）"
    foreach ($zip in $zips) {
        $size = (Get-Item $zip.Path).Length
        Write-Host ("    {0,-44} {1,12:N0} 字节" -f $zip.Name, $size)
    }
    Write-Host "    SHA-256 校验和：$sums"
    Write-Host ''
    Write-Host '    上传到 GitHub Release 时，附件是两个 zip 和 dist/SHA256SUMS.txt。'
} finally {
    Pop-Location
}
