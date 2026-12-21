# Microsoft Store 上架（MSIX）

`packaging/msix/` 把 Windows 版打成 MSIX，用来提交到 Microsoft Store（Partner Center）。
商店会自动用 Microsoft 的证书重签上传的包，所以**上架不需要自己买代码签名证书**；
只有本机侧载测试才需要自签名证书（见第 6 节）。

相关文件：

```
packaging/msix/
  Package.appxmanifest.in     MSIX 清单模板（占位符由构建脚本替换）
  build-msix.ps1              构建 .msix / .msixupload 的脚本
  Assets/                     清单引用的 23 张 PNG（由 make_icon 生成，已入库）
packaging/store/
  AppTileIcon_300x300.png     商店列表的 1:1 图标（由 make_icon 生成）
  README.md                   商店素材清单与截图要求
  listing.en-US.md            英文商店文案（可直接粘贴）
  listing.zh-CN.md            中文商店文案
  privacy-policy.md           可托管的隐私政策文本
```

## 1. 前置条件

- Windows 10 / 11。
- **Windows SDK**：`makeappx.exe`、`makepri.exe`（侧载签名另需 `signtool.exe`）。它们不必在
  `PATH` 里，脚本会去 `%ProgramFiles(x86)%\Windows Kits\10\bin\<版本>\x64\` 找版本号最高的那份。
- Rust 稳定版工具链。
- PowerShell 7（`pwsh`）。
- 已注册的 Microsoft Store 开发者账号。

## 2. 产品标识（已预置）

英文 / 国际版（`litesee.exe`）在 Partner Center 的产品标识已经写进 `build-msix.ps1` 作为默认值：

| 清单字段 | Partner Center 字段 | 值 |
| --- | --- | --- |
| `Identity/@Name` | Package/Identity/Name | `VeriToken.LiteSee` |
| `Identity/@Publisher` | Package/Identity/Publisher | `CN=6A789E0F-E2A4-4AA3-BF18-D79400E7AEA4` |
| `Properties/PublisherDisplayName` | Package/Properties/PublisherDisplayName | `VeriToken` |

在 Partner Center 保留的名称必须是 `LiteSee`，与脚本默认的 `DisplayName` 一致。
如果要为别的账号/产品打包，用参数或环境变量覆盖（优先级：参数 → 环境变量 → 预置值）：

| 参数 | 环境变量 |
| --- | --- |
| `-IdentityName` | `LITESEE_IDENTITY_NAME` |
| `-Publisher` | `LITESEE_PUBLISHER` |
| `-PublisherDisplayName` | `LITESEE_PUBLISHER_DISPLAY_NAME` |

> 清单里的 `Identity` 三项必须与 Partner Center「产品管理 → 产品标识」页完全一致，否则商店会拒绝上传或认证失败。
>
> **中文版是另一个独立可执行程序**（`litesee-zh.exe`），需要单独保留一个 Store 产品并使用该产品的
> 三项标识（`-Edition zh` 打包）。同一个 `Identity Name` 不能同时作为英文版和中文版两个产品上架。

## 3. 图标资源

`examples/make_icon.rs` 除了 `assets/` 下的 exe 图标，还会用同一套绘制代码渲染：

- `packaging/msix/Assets/`：清单用到的 23 张 PNG。每个尺寸单独渲染（16/24/32 走简化字形，
  其余走完整「源码 | 预览」分栏），不是把大图缩小。文件名里的 `scale-*` / `targetsize-*`
  是 Windows 的资源限定符，由 `resources.pri` 在运行时按显示缩放挑选。
- `packaging/store/AppTileIcon_300x300.png`：商店列表的 1:1 图标。

这些文件已经入库；**改了绘制代码或配色之后**要重新生成：

```powershell
cargo run --release --example make_icon
```

`build-msix.ps1` 打包前会逐张核对尺寸（不符就拒绝打包），也可以加 `-RegenerateAssets`
让脚本先跑一遍 `make_icon`。

## 4. 构建

```powershell
# 英文 / 国际版（默认）：litesee.exe
pwsh -File packaging/msix/build-msix.ps1 -PackageVersion 1.0.0.0

# 简体中文版：litesee-zh.exe（用中文版自己的 Store 产品标识）
pwsh -File packaging/msix/build-msix.ps1 -Edition zh -PackageVersion 1.0.0.0 `
  -IdentityName '<中文版 Identity Name>' `
  -Publisher 'CN=<中文版 Publisher GUID>' `
  -PublisherDisplayName '<中文版发布者显示名>'
```

产物都在 `dist/msix/` 下（`/dist` 已在 `.gitignore` 里）：

| 文件 | 用途 |
| --- | --- |
| `LiteSee_<版本>_<arch>.msixupload` | **推荐上传**：`.msix` + `.appxsym`（压缩的 PDB，用于商店崩溃分析）的 zip |
| `LiteSee_<版本>_<arch>.msix` | 裸包；只上传它也能通过验证，但没有崩溃分析符号 |
| `SHA256SUMS.txt` | 校验和（`sha256sum -c` 格式，LF 行尾） |
| `sideload/*.signed.msix` | 传了 `-PfxPath` / `-CertThumbprint` 才有，只用于本机侧载 |
| `stage/` | 打包前的目录（AppxManifest.xml、exe、Assets、resources.pri），排查时看这个 |

脚本做的事：`cargo build --release --locked`（已有 release exe 时复用，`-Rebuild` 强制重建）→
核对全部图标 → 展开清单 → `makepri` 生成 `resources.pri` 并确认 5 档 scale 与 targetsize
都在同一个索引里 → `makeappx pack` → `makeappx unpack` 回读校验（含 exe 哈希）→ 生成
`.msixupload` 和校验和。

### 版本号规则

MSIX 版本是四段整数 `Major.Minor.Build.Revision`：

- `Major` 不能为 0；每段 0–65535；
- **`Revision`（第四段）必须为 0**：商店保留这一段，提交后由商店改写；
- `Cargo.toml` 是 semver，当前的 `0.1.1` 不能直接当 MSIX 版本用。

因此包版本单独用 `-PackageVersion` 指定；不指定时，Cargo 版本 ≥ 1 就用
`Cargo 版本 + ".0"`，否则默认 `1.0.0.0` 并警告。**每次更新商店包都要传一个比上次更高的
版本号**（例如 `1.0.1.0`），否则 Partner Center 会拒绝或客户收不到更新。应用内「关于」
显示的是 `Cargo.toml` 的版本；建议把两者一起升（应用正式上架时通常顺手把 crate 版本升到
`1.0.0`）。

### 其它参数

| 参数 | 说明 |
| --- | --- |
| `-Edition en\|zh` | 打包哪个可执行程序：`en` 英文 / 国际版 `litesee.exe`（默认）；`zh` 中文版 `litesee-zh.exe`。清单语言随之为 `en-US` / `zh-CN` |
| `-DisplayName` | 清单里的 DisplayName（默认 `LiteSee`），须匹配商店保留的名称 |
| `-Architecture x64\|x86\|arm64` | 一般不用传，从 `-Target` 推出 |
| `-Target <三元组>` | 交叉编译目标（如 `aarch64-pc-windows-msvc`） |
| `-Rebuild` | 即使 release exe 已存在也重新构建 |
| `-RegenerateAssets` | 先运行 `make_icon` 重绘全部图标后打包 |
| `-SkipUpload` | 不生成 `.msixupload` |
| `-PfxPath` / `-PfxPassword` / `-CertThumbprint` | 额外签一份侧载测试包（见第 6 节） |
| `-TimestampUrl` | 签名时可选的时间戳服务器；离线侧载不需要 |

默认构建宿主架构（x64 机器上是 x64）。ARM64 原生包：

```powershell
rustup target add aarch64-pc-windows-msvc
pwsh -File packaging/msix/build-msix.ps1 -Target aarch64-pc-windows-msvc ...
```

## 5. 上传并提交到 Partner Center

1. **Packages**：把 `dist/msix/LiteSee_<版本>_<arch>.msixupload` 拖进去（或上传裸 `.msix`）。
   上传的是**未签名**的包即可，商店在通过认证后重签；**不要**上传 `sideload/` 里用自签名证书
   签过的测试包。等待校验显示 **Validated**，设备家族选 Windows 10/11 桌面。
2. **Properties / 能力声明**：包只申请了 `runFullTrust`（受限能力）。提交时要填用途说明，
   可使用：
   > LiteSee is a native Win32 desktop application. Full trust (`runFullTrust`) is required to
   > launch its Win32 executable, show native open/save file dialogs, and read/write the Markdown
   > files the user explicitly selects. The app requests no other capabilities; it contains no
   > telemetry, no online accounts, and no advertising.

   中文文案与认证备注见 `packaging/store/listing.zh-CN.md`。
3. **Store listing**：英文 / 国际版产品上传 `packaging/store/listing.en-US.md` 的文案；中文版
   产品上传 `listing.zh-CN.md` 的文案。素材（图标、截图）清单见 `packaging/store/README.md`。
   隐私政策 URL 可把 `packaging/store/privacy-policy.md` 的文本托管在任何公开页面后填入。
4. **Age rating**：完成 IARC 问卷（没有不当内容、没有用户互动/广告/内购）。
5. **Notes for certification**：粘贴 listing 文件里的测试步骤与 `runFullTrust` 说明。
6. 提交认证。通过后商店会用 Microsoft 证书重签并发布包。

## 6. 本机侧载测试（可选）

商店版使用 `Windows.FullTrustApplication`，安装后就是一个带包身份的普通桌面程序。想在上传前
用真实 MSIX 安装流程验证，需要让包被**这台机器信任的证书**签名：

1. 在「设置 → 系统 → 开发者选项」里打开开发人员模式（或启用侧载）。
2. 创建一张主题与 `Identity/@Publisher` **完全一致**的自签名代码签名证书。本项目的 Publisher 是
   `CN=6A789E0F-E2A4-4AA3-BF18-D79400E7AEA4`：

   ```powershell
   $cert = New-SelfSignedCertificate -Type CodeSigningCert `
     -Subject 'CN=6A789E0F-E2A4-4AA3-BF18-D79400E7AEA4' `
     -CertStoreLocation Cert:\CurrentUser\My `
     -KeyExportPolicy Exportable
   $pwd = ConvertTo-SecureString 'litesee' -AsPlainText -Force
   Export-PfxCertificate -Cert $cert -FilePath "$env:TEMP\litesee-test.pfx" -Password $pwd
   Export-Certificate -Cert $cert -FilePath "$env:TEMP\litesee-test.cer"
   Import-Certificate -FilePath "$env:TEMP\litesee-test.cer" -CertStoreLocation Cert:\CurrentUser\TrustedPeople
   ```

   证书主题必须等于清单的 `Publisher`，否则 `signtool` 会拒绝签名。
3. 带 `-PfxPath`（或已导入证书存储时的 `-CertThumbprint`）重新构建，产出
   `dist/msix/sideload/LiteSee_<版本>_<arch>.signed.msix`。
4. 安装：

   ```powershell
   Add-AppxPackage dist\msix\sideload\LiteSee_1.0.0.0_x64.signed.msix
   ```

   卸载：`Get-AppxPackage *LiteSee* | Remove-AppxPackage`（或从开始菜单卸载）。
   测试完把 `$env:TEMP\litesee-test.cer` 从「受信任的人」存储里删掉。

`signtool verify /pa` 在证书还没被信任时会失败，脚本对这种情况只给警告——签名已经写入，
把证书导入受信任存储后再安装即可。

## 7. 包里有什么 / 清单要点

- `litesee.exe`（默认）或 `litesee-zh.exe`（`-Edition zh`）：与 `build-release.ps1` 相同的 release 构建（PE 里带图标资源）。
- `LICENSE.txt`：MIT 许可证（随二进制分发）。
- `AppxManifest.xml`：由 `Package.appxmanifest.in` 展开。
  - `EntryPoint="Windows.FullTrustApplication"` + `rescap:runFullTrust`：完整信任 Win32 桌面程序。
  - 只申请 `runFullTrust`，没有网络等其它能力。
  - 最低系统 `Windows.Desktop 10.0.17763.0`（Windows 10 1809），`MaxVersionTested 10.0.26100.0`。
  - 清单语言：英文 / 国际版 `en-US`，中文版 `zh-CN`；每个可执行程序只有自己版本的界面语言。
  - 注册 `.md` / `.markdown` 文件关联（只是"打开方式"候选，不抢默认程序）。从资源管理器用
    LiteSee 打开文件时路径作为第一个参数传入，`src/app.rs` 已经支持。文件关联不会自动打开
    应用内其它逻辑，也不会绕过未保存确认。
- `Assets/`：23 张 PNG（`scale-100/125/150/200/400` 与 `targetsize-16/24/32/48/256`）。
- `resources.pri`：由 `makepri` 生成，索引名等于 `Identity/@Name`，包含所有缩放候选。
  构建脚本特意删掉了 `createconfig` 默认写出的 `<packaging>` 段——否则各缩放会被拆成单独的
  `resources.scale-*.pri`，而单个 `.msix` 只读取根目录的 `resources.pri`。
- 首选项、窗口大小、最近文件仍保存在用户配置目录（eframe persistence），卸载包时系统按
  常规应用数据处理；文档内容只存在用户选择的原文件里。

## 8. 更新已上架的包

1. 升版本：`-PackageVersion` 传一个比已发布版本更高的四段版本（例如 `1.0.1.0`）。
2. 重新构建并上传新的 `.msixupload`。
3. 商店按版本号决定更新；第四段仍保持 0。

## 9. 常见问题

| 现象 | 原因 / 处理 |
| --- | --- |
| 上传后提示 Identity / Publisher 不匹配 | 清单与 Partner Center「产品管理 → 产品标识」不一致；检查是否用 `-IdentityName` / `-Publisher` / `-PublisherDisplayName` 覆盖了预置值 |
| 版本被拒 | 第一段为 0、第四段不是 0、某段超过 65535，或没有高于线上版本 |
| 开始菜单/任务栏图标模糊 | 只提供了基底图；确认 `Assets/` 下的 `scale-*` / `targetsize-*` 都在，且 `resources.pri` 已打进包 |
| 任务栏不显示图标或显示默认图标 | 检查 exe 里是否有图标资源（`build.rs` + `assets/litesee.rc`），以及清单里的 `Square44x44Logo` / `StoreLogo` 路径 |
| 侧载 `Add-AppxPackage` 报证书不受信任 | 自签名证书未导入「受信任的人」，或证书主题与 `Identity/@Publisher` 不一致 |
| `makepri` / `makeappx` 找不到 | 安装 Windows SDK，或把 `...\Windows Kits\10\bin\<版本>\x64` 加进 `PATH` |
| 交叉编译 arm64 后仍打 x64 包 | 需要 `-Target aarch64-pc-windows-msvc`（脚本从目标三元组推架构） |
