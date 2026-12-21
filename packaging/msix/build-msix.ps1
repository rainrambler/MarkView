<#
    把 Windows 版打成可提交 Microsoft Store 的 MSIX（以及推荐上传的 .msixupload）。

        pwsh -File packaging/msix/build-msix.ps1
        pwsh -File packaging/msix/build-msix.ps1 -Edition zh

    -Edition 选择要打包的可执行程序（默认 en）：
        en  英文 / 国际版 litesee.exe（不含中文平台文章美化；当前 Store 产品使用它）
        zh  简体中文版 litesee-zh.exe（完整功能；需要为该版本单独准备一个 Store 产品标识）

    产物（都在 dist/msix/ 下，`/dist` 已在 .gitignore 里）：
        LiteSee_<四段版本>_<arch>.msix          交给 Partner Center 的包（不需要自己签名，商店会重签）
        LiteSee_<四段版本>_<arch>.msixupload    推荐上传：上面那个 .msix + 符号文件 .appxsym 的 zip
        SHA256SUMS.txt                          校验和（sha256sum -c 格式，LF 行尾）
        sideload/                               只有在传了 -PfxPath / -CertThumbprint 时才生成，用于本机侧载测试

    产品标识已按当前 Partner Center 应用预置：
        IdentityName          VeriToken.LiteSee
        Publisher             CN=6A789E0F-E2A4-4AA3-BF18-D79400E7AEA4
        PublisherDisplayName  VeriToken
    要打别的账号/产品的包时，用 -IdentityName / -Publisher / -PublisherDisplayName，或环境变量
    LITESEE_IDENTITY_NAME / LITESEE_PUBLISHER / LITESEE_PUBLISHER_DISPLAY_NAME 覆盖。

    版本号：MSIX 要求四段整数，第一段不能为 0，第四段必须留给商店（提交时写 0）。Cargo.toml 的
    版本号是 semver，0.x.y 不能直接用，所以包版本通过 -PackageVersion 单独指定（默认 1.0.0.0，
    或当 Cargo 版本 >= 1 时取 Cargo 版本 + ".0"）。以后每次更新商店包都要传一个更高的版本号。

    依赖：Rust 工具链 + Windows SDK（makeappx.exe / makepri.exe；签名另需 signtool.exe）。
#>

param(
    # 仓库根目录，默认取脚本所在目录的上两层（packaging/msix/ → 仓库根）
    [string]$Root,

    # Rust 目标三元组，默认宿主；交叉编译（如 arm64）时显式传：
    #   -Target aarch64-pc-windows-msvc -Architecture arm64
    [string]$Target,

    [ValidateSet('x64', 'x86', 'arm64')]
    [string]$Architecture,

    # Partner Center 产品标识。留空时依次取环境变量 → 本项目的预置值（VeriToken.LiteSee）。
    [string]$IdentityName,
    [string]$Publisher,
    [string]$PublisherDisplayName,

    # 商店里保留的应用名称（清单 DisplayName；Partner Center 检查它是否匹配保留名称）
    [string]$DisplayName = 'LiteSee',

    # 要打包的版本：en = 英文 / 国际版 litesee.exe（默认）；zh = 中文版 litesee-zh.exe
    [ValidateSet('en', 'zh')]
    [string]$Edition = 'en',

    # MSIX 版本：三段 x.y.z 或四段 x.y.z.0
    [string]$PackageVersion,

    # 即使 target/release/litesee.exe 已存在也重新 cargo build
    [switch]$Rebuild,

    # 先运行 examples/make_icon 重新生成图标与 MSIX 资源
    [switch]$RegenerateAssets,

    # 不生成 .msixupload（只要裸 .msix 时用）
    [switch]$SkipUpload,

    # 本机侧载测试签名（二选一）：证书文件 + 密码，或证书存储里的指纹。
    # 不传则产出未签名包，直接上传 Partner Center；商店会自己签名。
    [string]$PfxPath,
    [string]$PfxPassword,
    [string]$CertThumbprint,
    # 可选的时间戳服务器。侧载测试不需要；本机离线/被墙时留空即可。
    [string]$TimestampUrl = ''
)

$ErrorActionPreference = 'Stop'

# 在 Push-Location 之前把证书路径转成绝对路径，否则相对路径会按仓库根解析而不是调用者当前目录
if ($PfxPath) {
    $PfxPath = (Resolve-Path -LiteralPath $PfxPath).Path
}

if (-not $Root) {
    $Root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
}
$Root = (Resolve-Path -LiteralPath $Root).Path
$msixSource = Join-Path $Root 'packaging\msix'
$storeSource = Join-Path $Root 'packaging\store'

# ---------------------------------------------------------------- 工具函数

function Find-SdkTool([string]$Name) {
    # 先看 PATH，再翻 Windows SDK 的版本目录（取版本号最高的那个）
    $cmd = Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($cmd) { return $cmd.Source }

    $roots = @()
    if (${env:ProgramFiles(x86)}) { $roots += (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin') }
    if ($env:ProgramFiles) { $roots += (Join-Path $env:ProgramFiles 'Windows Kits\10\bin') }

    foreach ($toolRoot in $roots) {
        if (-not (Test-Path -LiteralPath $toolRoot)) { continue }
        $versionDirs = Get-ChildItem -LiteralPath $toolRoot -Directory |
            Where-Object { $_.Name -match '^\d+(\.\d+)+$' } |
            Sort-Object { [version]$_.Name } -Descending
        foreach ($versionDir in $versionDirs) {
            foreach ($sub in @('x64', 'x86')) {
                $candidate = Join-Path $versionDir.FullName "$sub\$Name"
                if (Test-Path -LiteralPath $candidate) { return $candidate }
            }
        }
    }
    throw "找不到 $Name。请安装 Windows 10/11 SDK（含 makeappx / makepri / signtool），或把相应目录加入 PATH。"
}

function Invoke-Native {
    # 运行外部命令：失败时把输出打出来再抛错，免得只看到一行“某某失败”却不知道原因
    param(
        [Parameter(Mandatory)][string]$Exe,
        [Parameter(Mandatory)][string[]]$Arguments,
        [Parameter(Mandatory)][string]$What
    )
    $output = & $Exe @Arguments 2>&1
    $code = $LASTEXITCODE
    if ($code -ne 0) {
        $output | ForEach-Object { Write-Host $_ }
        throw "$What 失败（退出码 $code）：$Exe $($Arguments -join ' ')"
    }
    return $output
}

function Read-PngSize([string]$Path) {
    $bytes = [System.IO.File]::ReadAllBytes($Path)
    $sig = @(0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A)
    if ($bytes.Length -lt 24) { throw "$Path 太短，不是 PNG" }
    for ($i = 0; $i -lt $sig.Length; $i++) {
        if ($bytes[$i] -ne $sig[$i]) { throw "$Path 不是 PNG（签名不对）" }
    }
    # IHDR 的宽高是 big-endian uint32，位于偏移 16 和 20。图标尺寸都很小，直接按整数累加即可。
    $w = ([int]$bytes[16] * 16777216) + ([int]$bytes[17] * 65536) + ([int]$bytes[18] * 256) + [int]$bytes[19]
    $h = ([int]$bytes[20] * 16777216) + ([int]$bytes[21] * 65536) + ([int]$bytes[22] * 256) + [int]$bytes[23]
    return @($w, $h)
}

function Write-Utf8NoBom([string]$Path, [string]$Text) {
    [System.IO.File]::WriteAllText($Path, $Text, [System.Text.UTF8Encoding]::new($false))
}

# ---------------------------------------------------------------- 目标 / 版本 / 标识

Push-Location $Root
try {
    # ---- Rust 目标与架构 ----
    $hostTriple = (& rustc -vV | Where-Object { $_ -like 'host:*' }) -replace '^host:\s*', ''
    if (-not $hostTriple) { throw 'rustc -vV 里没有 host 行' }
    if (-not $Target) { $Target = $hostTriple }
    $isHost = ($Target -eq $hostTriple)

    $arch = switch -Regex ($Target) {
        '^x86_64-'  { 'x64'; break }
        '^aarch64-' { 'arm64'; break }
        '^i686-'    { 'x86'; break }
        default     { throw "不认识的 Rust 目标三元组：$Target（需要 x86_64-* / aarch64-* / i686-*）" }
    }
    if ($Architecture -and $Architecture -ne $arch) {
        throw "-Architecture $Architecture 与 -Target $Target 推出的架构 $arch 不一致"
    }

    # ---- 包版本 ----
    $cargoVersion = (Select-String -LiteralPath (Join-Path $Root 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' |
        Select-Object -First 1).Matches[0].Groups[1].Value
    if (-not $cargoVersion) { throw '读不出 Cargo.toml 里的 version' }

    if (-not $PackageVersion) {
        if ($cargoVersion -match '^[1-9]\d*\.\d+\.\d+$') {
            $PackageVersion = "$cargoVersion.0"
        } else {
            $PackageVersion = '1.0.0.0'
            Write-Warning "Cargo.toml 版本是 $cargoVersion：MSIX 要求第一段非 0、第四段为 0，所以包版本默认用 1.0.0.0。更新商店包时请用 -PackageVersion 指定更高的版本。"
        }
    }
    if ($PackageVersion -match '^\d+\.\d+\.\d+$') { $PackageVersion = "$PackageVersion.0" }
    if ($PackageVersion -notmatch '^(\d+)\.(\d+)\.(\d+)\.(\d+)$') {
        throw "MSIX 版本必须形如 1.2.3.0（四段非负整数），收到：$PackageVersion"
    }
    $parts = @($Matches[1], $Matches[2], $Matches[3], $Matches[4] | ForEach-Object { [int]$_ })
    if ($parts[0] -lt 1) { throw 'MSIX 版本第一段不能为 0（商店要求）' }
    if (($parts | Where-Object { $_ -gt 65535 }).Count -gt 0) { throw 'MSIX 版本每一段必须在 0..65535 之间' }
    if ($parts[3] -ne 0) { throw 'MSIX 版本第四段必须为 0：它留给商店使用' }
    $msixVersion = $parts -join '.'

    # ---- 标识 ----
    if (-not $IdentityName) { $IdentityName = $env:LITESEE_IDENTITY_NAME }
    if (-not $Publisher) { $Publisher = $env:LITESEE_PUBLISHER }
    if (-not $PublisherDisplayName) { $PublisherDisplayName = $env:LITESEE_PUBLISHER_DISPLAY_NAME }

    # 本项目在 Partner Center 的产品标识（产品管理 → 产品标识）
    if (-not $IdentityName) { $IdentityName = 'VeriToken.LiteSee' }
    if (-not $Publisher) { $Publisher = 'CN=6A789E0F-E2A4-4AA3-BF18-D79400E7AEA4' }
    if (-not $PublisherDisplayName) { $PublisherDisplayName = 'VeriToken' }

    if ($IdentityName -notmatch '^[A-Za-z0-9](?:[A-Za-z0-9.\-]{1,48}[A-Za-z0-9])?$') {
        throw "IdentityName 不合法：$IdentityName（3–50 个字符，只能含字母、数字、点和连字符，首尾不能是点/连字符）"
    }
    if ($Publisher -notmatch '^CN=.+') {
        throw "Publisher 必须是证书主题格式，以 CN= 开头，例如 CN=01234567-89AB-CDEF-0123-456789ABCDEF；收到：$Publisher"
    }
    if ($DisplayName.Length -gt 256 -or $PublisherDisplayName.Length -gt 256) {
        throw 'DisplayName / PublisherDisplayName 过长（清单上限 256 字符）'
    }

    if ($Edition -eq 'zh' -and $IdentityName -eq 'VeriToken.LiteSee') {
        Write-Warning '中文版与英文版是两个独立可执行程序；这里仍用 VeriToken.LiteSee 打包。若中文版要单独上架，请用 -IdentityName / -Publisher / -PublisherDisplayName 传入中文版自己的 Store 产品标识。'
    }

    $binaryName = if ($Edition -eq 'zh') { 'litesee-zh.exe' } else { 'litesee.exe' }
    $manifestLanguage = if ($Edition -eq 'zh') { 'zh-CN' } else { 'en-US' }

    $description = (Select-String -LiteralPath (Join-Path $Root 'Cargo.toml') -Pattern '^description\s*=\s*"([^"]+)"' |
        Select-Object -First 1).Matches[0].Groups[1].Value
    if (-not $description) { $description = 'A native Markdown editor and viewer with live preview' }

    Write-Host "==> LiteSee $msixVersion · $arch · $Target · $Edition（$binaryName）"
    Write-Host "    Identity  $IdentityName"
    Write-Host "    Publisher $Publisher"

    # ---------------------------------------------------------------- 构建
    $cargoCommon = @('--release', '--locked')
    if (-not $isHost) { $cargoCommon += @('--target', $Target) }

    if ($RegenerateAssets) {
        Write-Host '==> 重绘图标与 MSIX 资源（examples/make_icon）'
        # 宿主目标不带 --target，避免多出一份 target/<triple> 目录；
        # 交叉目标时 make_icon 只是普通的宿主工具，不需要 --target。
        & cargo run --release --locked --example make_icon
        if ($LASTEXITCODE -ne 0) { throw '重新生成图标失败（cargo run --example make_icon）' }
    }

    $exe = if ($isHost) {
        Join-Path $Root "target\release\$binaryName"
    } else {
        Join-Path $Root "target\$Target\release\$binaryName"
    }
    if ($Rebuild -or -not (Test-Path -LiteralPath $exe)) {
        Write-Host "==> cargo build $($cargoCommon -join ' ')"
        & cargo build @cargoCommon
        if ($LASTEXITCODE -ne 0) { throw 'cargo build --release --locked 失败' }
    } else {
        Write-Host "==> 复用已存在的 $exe（要强制重建加 -Rebuild）"
    }
    if (-not (Test-Path -LiteralPath $exe)) { throw "构建后仍找不到 $exe" }

    # ---------------------------------------------------------------- 校验图标资源
    # 清单只引用三个不带限定符的基底文件；qualified 文件由 resources.pri 在运行时按缩放挑选。
    # 缺一张、或者某张尺寸不对，都等到商店认证或用户任务栏里才发现，所以打包前就逐张核对。
    $expectedAssets = @(
        # Square44x44Logo
        @{ Name = 'Square44x44Logo.png'; Size = 44 },
        @{ Name = 'Square44x44Logo.scale-100.png'; Size = 44 },
        @{ Name = 'Square44x44Logo.scale-125.png'; Size = 55 },
        @{ Name = 'Square44x44Logo.scale-150.png'; Size = 66 },
        @{ Name = 'Square44x44Logo.scale-200.png'; Size = 88 },
        @{ Name = 'Square44x44Logo.scale-400.png'; Size = 176 },
        @{ Name = 'Square44x44Logo.targetsize-16.png'; Size = 16 },
        @{ Name = 'Square44x44Logo.targetsize-24.png'; Size = 24 },
        @{ Name = 'Square44x44Logo.targetsize-32.png'; Size = 32 },
        @{ Name = 'Square44x44Logo.targetsize-48.png'; Size = 48 },
        @{ Name = 'Square44x44Logo.targetsize-256.png'; Size = 256 },
        # Square150x150Logo
        @{ Name = 'Square150x150Logo.png'; Size = 150 },
        @{ Name = 'Square150x150Logo.scale-100.png'; Size = 150 },
        @{ Name = 'Square150x150Logo.scale-125.png'; Size = 188 },
        @{ Name = 'Square150x150Logo.scale-150.png'; Size = 225 },
        @{ Name = 'Square150x150Logo.scale-200.png'; Size = 300 },
        @{ Name = 'Square150x150Logo.scale-400.png'; Size = 600 },
        # StoreLogo
        @{ Name = 'StoreLogo.png'; Size = 50 },
        @{ Name = 'StoreLogo.scale-100.png'; Size = 50 },
        @{ Name = 'StoreLogo.scale-125.png'; Size = 63 },
        @{ Name = 'StoreLogo.scale-150.png'; Size = 75 },
        @{ Name = 'StoreLogo.scale-200.png'; Size = 100 },
        @{ Name = 'StoreLogo.scale-400.png'; Size = 200 }
    )
    $assetDir = Join-Path $msixSource 'Assets'
    foreach ($asset in $expectedAssets) {
        $assetPath = Join-Path $assetDir $asset.Name
        if (-not (Test-Path -LiteralPath $assetPath)) {
            throw "缺少 MSIX 资源 $assetPath。先运行 cargo run --release --example make_icon，或给本脚本加 -RegenerateAssets。"
        }
        $size = Read-PngSize $assetPath
        if ($size[0] -ne $asset.Size -or $size[1] -ne $asset.Size) {
            throw "$($asset.Name) 尺寸是 $($size[0])×$($size[1])，应为 $($asset.Size)×$($asset.Size)。重新运行 cargo run --release --example make_icon。"
        }
    }
    $storeTile = Join-Path $storeSource 'AppTileIcon_300x300.png'
    if (Test-Path -LiteralPath $storeTile) {
        $tileSize = Read-PngSize $storeTile
        if ($tileSize[0] -ne 300 -or $tileSize[1] -ne 300) {
            throw "商店 AppTileIcon_300x300.png 尺寸是 $($tileSize[0])×$($tileSize[1])，应为 300×300"
        }
    } else {
        Write-Warning "缺少商店用 300×300 图标 $storeTile；可运行 cargo run --release --example make_icon 生成。"
    }
    Write-Host "==> 图标资源核对通过（$($expectedAssets.Count) 张）"

    # ---------------------------------------------------------------- 组装 stage
    $dist = Join-Path $Root 'dist\msix'
    $stage = Join-Path $dist 'stage'
    if (Test-Path -LiteralPath $dist) { Remove-Item -LiteralPath $dist -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $stage | Out-Null

    Copy-Item -LiteralPath $exe -Destination (Join-Path $stage $binaryName)
    Copy-Item -LiteralPath $assetDir -Destination (Join-Path $stage 'Assets') -Recurse
    if (Test-Path -LiteralPath (Join-Path $Root 'LICENSE')) {
        Copy-Item -LiteralPath (Join-Path $Root 'LICENSE') -Destination (Join-Path $stage 'LICENSE.txt')
    }

    # ---- 展开清单模板 ----
    $manifestTemplate = Get-Content -LiteralPath (Join-Path $msixSource 'Package.appxmanifest.in') -Raw -Encoding UTF8
    $tokens = [ordered]@{
        '{{IDENTITY_NAME}}'          = $IdentityName
        '{{PUBLISHER}}'              = $Publisher
        '{{PUBLISHER_DISPLAY_NAME}}' = $PublisherDisplayName
        '{{DISPLAY_NAME}}'           = $DisplayName
        '{{DESCRIPTION}}'            = $description
        '{{VERSION}}'                = $msixVersion
        '{{ARCH}}'                   = $arch
        '{{EXECUTABLE}}'             = $binaryName
        '{{LANGUAGE}}'               = $manifestLanguage
    }
    foreach ($token in $tokens.Keys) {
        $manifestTemplate = $manifestTemplate.Replace($token, [System.Security.SecurityElement]::Escape([string]$tokens[$token]))
    }
    if ($manifestTemplate.Contains('{{')) { throw 'AppxManifest 里还有没替换的占位符' }
    $manifestPath = Join-Path $stage 'AppxManifest.xml'
    Write-Utf8NoBom $manifestPath $manifestTemplate

    # 回读 XML：拼错一个标签，MakeAppx 只会给一句不痛不痒的错，这里先把字段对上
    [xml]$parsedManifest = $manifestTemplate
    $identity = $parsedManifest.Package.Identity
    if ($identity.Name -ne $IdentityName -or $identity.Publisher -ne $Publisher -or $identity.Version -ne $msixVersion -or $identity.ProcessorArchitecture -ne $arch) {
        throw '生成的 AppxManifest.xml 与传入的标识/版本不一致'
    }
    if ($parsedManifest.Package.Applications.Application.Executable -ne $binaryName) {
        throw "生成的 AppxManifest.xml 可执行文件不是 $binaryName"
    }

    # ---- resources.pri ----
    # scale-* / targetsize-* 资源只有在 PRI 里才能被外壳按缩放选中。createconfig 默认会写出
    # <packaging> 段，把各缩放拆成单独的 resources.scale-*.pri —— 那只适用于 bundle 里的资源包；
    # 单个 .msix 只读取根目录的 resources.pri，所以要把 <packaging> 整段删掉，让全部候选进同一个索引。
    $makepri = Find-SdkTool 'makepri.exe'
    $makeappx = Find-SdkTool 'makeappx.exe'
    $priconfig = Join-Path $dist 'priconfig.xml'
    Invoke-Native -Exe $makepri -Arguments @('createconfig', '/cf', $priconfig, '/dq', $manifestLanguage, '/o') -What 'makepri createconfig' | Out-Null
    [xml]$priXml = Get-Content -LiteralPath $priconfig -Raw -Encoding UTF8
    $packagingNode = $priXml.SelectSingleNode('/resources/packaging')
    if ($packagingNode) { [void]$priXml.DocumentElement.RemoveChild($packagingNode) }
    $priXml.Save($priconfig)

    $pri = Join-Path $stage 'resources.pri'
    Invoke-Native -Exe $makepri -Arguments @('new', '/pr', $stage, '/cf', $priconfig, '/of', $pri, '/in', $IdentityName, '/o') -What 'makepri new' | Out-Null
    if (-not (Test-Path -LiteralPath $pri)) { throw 'makepri 没有生成 resources.pri' }

    # 确认 5 档 scale 都在同一个 resources.pri 里（而不是被拆到别的文件）
    $priDump = Join-Path $dist 'resources-dump.xml'
    Invoke-Native -Exe $makepri -Arguments @('dump', '/if', $pri, '/of', $priDump, '/dt', 'detailed', '/o') -What 'makepri dump' | Out-Null
    $dumpText = Get-Content -LiteralPath $priDump -Raw -Encoding UTF8
    if ($dumpText -notmatch [regex]::Escape($IdentityName)) {
        throw "resources.pri 的资源映射名不是 $IdentityName（清单变了但 PRI 没按新名字重建？）"
    }
    foreach ($qualifier in @('scale-100', 'scale-125', 'scale-150', 'scale-200', 'scale-400', 'targetsize-256')) {
        if ($dumpText -notmatch [regex]::Escape($qualifier)) {
            throw "resources.pri 里缺少 $qualifier 候选：按缩放的图标会退化为拉伸"
        }
    }

    # ---------------------------------------------------------------- MakeAppx
    $baseName = "LiteSee_${msixVersion}_${arch}"
    $msix = Join-Path $dist "$baseName.msix"
    Invoke-Native -Exe $makeappx -Arguments @('pack', '/d', $stage, '/p', $msix, '/o') -What 'makeappx pack' | Out-Null

    # 解包回读：makeappx unpack 会逐块核对 AppxBlockMap 哈希，顺便确认清单、PRI、图标真的在包里
    $verifyDir = Join-Path $dist 'verify'
    Invoke-Native -Exe $makeappx -Arguments @('unpack', '/p', $msix, '/d', $verifyDir, '/o') -What 'makeappx unpack（回读校验）' | Out-Null
    foreach ($required in @('AppxManifest.xml', 'AppxBlockMap.xml', 'resources.pri', $binaryName, 'LICENSE.txt', 'Assets\Square44x44Logo.png', 'Assets\Square150x150Logo.scale-400.png')) {
        if (-not (Test-Path -LiteralPath (Join-Path $verifyDir $required))) {
            throw "回读的 MSIX 里缺少 $required"
        }
    }
    $exeHash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
    $packedExeHash = (Get-FileHash -LiteralPath (Join-Path $verifyDir $binaryName) -Algorithm SHA256).Hash
    if ($exeHash -ne $packedExeHash) { throw "包里的 $binaryName 与构建产物不一致" }
    Remove-Item -LiteralPath $verifyDir -Recurse -Force

    # ---------------------------------------------------------------- .msixupload
    # 商店推荐上传 .msixupload：本质是 zip，里面放 .msix 和 .appxsym（压缩的 .pdb，用于崩溃分析）。
    # Compress-Archive 会给不是 .zip 的后缀自动补 .zip，所以都先写临时 .zip 再改名。
    $uploadPath = $null
    $appxSym = $null
    if (-not $SkipUpload) {
        $uploadStage = Join-Path $dist 'upload'
        New-Item -ItemType Directory -Force -Path $uploadStage | Out-Null
        Copy-Item -LiteralPath $msix -Destination $uploadStage

        $pdb = [System.IO.Path]::ChangeExtension($exe, '.pdb')
        if (Test-Path -LiteralPath $pdb) {
            $appxSym = Join-Path $uploadStage "$baseName.appxsym"
            $tmpSym = Join-Path $dist 'appxsym.tmp.zip'
            Compress-Archive -LiteralPath $pdb -DestinationPath $tmpSym -CompressionLevel Optimal
            Move-Item -LiteralPath $tmpSym -Destination $appxSym
        } else {
            Write-Warning "找不到 $pdb，.msixupload 里将没有 .appxsym（商店崩溃分析会缺少符号，但可以上传）。"
        }

        $uploadPath = Join-Path $dist "$baseName.msixupload"
        $tmpUpload = Join-Path $dist 'upload.tmp.zip'
        Compress-Archive -Path (Join-Path $uploadStage '*') -DestinationPath $tmpUpload -CompressionLevel Optimal
        Move-Item -LiteralPath $tmpUpload -Destination $uploadPath
        Remove-Item -LiteralPath $uploadStage -Recurse -Force
    }

    # ---------------------------------------------------------------- 侧载测试签名（可选）
    $signedMsix = $null
    if ($PfxPath -or $CertThumbprint) {
        $signtool = Find-SdkTool 'signtool.exe'
        $sideloadDir = Join-Path $dist 'sideload'
        New-Item -ItemType Directory -Force -Path $sideloadDir | Out-Null
        $signedMsix = Join-Path $sideloadDir "$baseName.signed.msix"
        Copy-Item -LiteralPath $msix -Destination $signedMsix

        $signArgs = @('sign', '/fd', 'SHA256')
        if ($PfxPath) {
            $signArgs += @('/f', $PfxPath)
            if ($PfxPassword) { $signArgs += @('/p', $PfxPassword) }
        } else {
            $signArgs += @('/sha1', $CertThumbprint)
        }
        if ($TimestampUrl) { $signArgs += @('/tr', $TimestampUrl, '/td', 'SHA256') }
        $signArgs += $signedMsix
        Invoke-Native -Exe $signtool -Arguments $signArgs -What 'signtool sign' | Out-Null

        # /pa 会校验证书链；自签名测试证书不在这台机器的信任存储里时这里会失败，
        # 但签名本身已经写进去了 —— 只警告，不当作打包失败。
        $verifyOutput = & $signtool verify /pa /v $signedMsix 2>&1
        if ($LASTEXITCODE -ne 0) {
            Write-Warning "已签名 $signedMsix，但本机不信任这张证书（signtool verify /pa 未通过）。自签名证书要先导入『受信任的人』存储，才能侧载安装。"
        }
        Write-Host "==> 侧载测试包：$signedMsix"
    }

    # ---------------------------------------------------------------- 校验和 + 摘要
    $sums = Join-Path $dist 'SHA256SUMS.txt'
    $sumLines = foreach ($file in @($msix, $uploadPath, $appxSym)) {
        if ($file -and (Test-Path -LiteralPath $file)) {
            $h = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLower()
            "$h  $(Split-Path -Leaf $file)"
        }
    }
    # 和 build-release.ps1 一样用 LF：sha256sum -c 会把 CR 当成文件名的一部分
    [System.IO.File]::WriteAllText($sums, (($sumLines -join "`n") + "`n"), [System.Text.Encoding]::ASCII)

    Write-Host ''
    Write-Host "==> 完成（$msixVersion · $arch）"
    foreach ($file in @($msix, $uploadPath, $appxsym, $signedMsix)) {
        if ($file -and (Test-Path -LiteralPath $file)) {
            Write-Host ("    {0,-44} {1,12:N0} 字节" -f (Split-Path -Leaf $file), (Get-Item -LiteralPath $file).Length)
        }
    }
    Write-Host "    校验和：$sums"
    Write-Host ''
    Write-Host '    上架：把 .msixupload（或 .msix）拖进 Partner Center → 包 页面。商店会自动重签，'
    Write-Host '          不需要自己签名；上架步骤与商店素材见 packaging/msix/README.md。'
} finally {
    Pop-Location
}
