# LiteSee

[English](README.md) · **简体中文**

一个用 Rust 写的原生 Markdown 编辑器 / 查看器：**左边写源码，右边实时渲染**。
不需要 Node、不需要浏览器、不套系统 WebView —— 编译出来就是一个可直接双击运行的二进制。

![LiteSee 打开一篇 Markdown 文档，左边编辑、右边实时预览](assets/screenshots/app.png)

```bash
cargo run                        # litesee.exe — 英文 / 国际版
cargo run --bin litesee-zh       # litesee-zh.exe — 简体中文版
cargo run -- 笔记.md              # 直接打开指定文件（也支持把文件拖进窗口）
```

## 界面

```
┌──────────────────────────────────────────────────────────────┐
│ 文件  编辑  视图  帮助                                    ● 未保存 │
├──────────┬───────────────────────────┬───────────────────────┤
│ 大纲      │ 1  # 标题                 │  标题                 │
│  H1 标题  │ 2                          │                       │
│  H2 小节  │ 3  正文 **加粗**          │  正文 加粗            │
│  H3 细节  │ 4                          │                       │
├──────────┴───────────────────────────┴───────────────────────┤
│ 笔记.md │ 3:12 │ 37 行 213 词 446 字符 │ LF │ 分栏 编辑 预览 │
└──────────────────────────────────────────────────────────────┘
```

## 功能

**编辑**
- 行号槽（软换行的续行不编号，长行换行后行号依然对齐）
- Markdown 语法高亮，主题跟随深浅色
- 当前行左侧有强调竖条
- 撤销 / 重做（⌘Z / ⌘⇧Z）
- 一键格式化：加粗、斜体、删除线、行内代码、链接、列表、引用、标题
- 插入表格：可选行列数与对齐方式，自动留空行并把光标放进第一个表头单元格
- 插入图片：选本地文件后写成相对文档目录的链接（跨目录时退回绝对 `file://` URI），
  选中的文字会变成图片描述
- 插入脚注（⌘⌥F）：在光标处插入 `[^N]`，并在文末补上同编号的 `[^N]:` 定义；
  选中的文字会直接成为注释内容
- **源码适配**：`编辑 → 适配为公众号文章 / 适配为知乎文章`，按平台规则把外链、脚注、
  告警框、标题层级等降级/内联，并规范空行；改写前可逐项开关规则、预览变更，**不配快捷键**
- 查找栏：⌘F，实时匹配计数，⌘G / ⌘⇧G 上下跳转；⌘H 展开替换行，可替换当前一处或全部匹配，
  遵循大小写开关，正确处理中文等多字节字符

**预览**
- GFM 全量支持：表格、删除线、任务列表、脚注、告警框
- 脚注定义统一收进文末注释区，和 HTML 导出的阅读顺序一致
- 代码块语法高亮（syntect），行内图片和本地图片都能显示
- **Mermaid 流程图直接画出来**（纯 Rust 渲染，不需要 Node / 浏览器），语法错了退回显示源码
- **LaTeX 公式**（行内 `$...$`、块级 `$$...$$`）由 RaTeX（KaTeX 的 Rust 移植）排版，
  KaTeX 字体直接编进二进制；基线跟着正文走，深浅色主题都跟随，语法错了退回显示源码
- **预览里的任务列表复选框可以直接点**，改动会写回源文本
- **阅读主题**：`视图 → 阅读主题` 可切「默认 / 公众号体 / 知乎体」，按目标平台的字号、
  字色、代码块底色和 677/690px 栏宽预览文章，深浅色都适配

**文件**
- 系统原生文件对话框（rfd）
- 保存时原样保留 CRLF / LF 换行风格与 UTF-8 BOM，不污染 git diff
- 导出为 HTML（自带样式，跟随系统深浅色，可直接打印；公式烘成内联 SVG —— 矢量、跟着
  `currentColor` 走主题、不挂 KaTeX 也不联网，代价是文件大一点）。GFM 脚注按首次引用顺序
  编号，统一收进带样式的文末注释区，并提供返回正文的回跳链接
- 导出为 Word（`.docx`）：生成真正可编辑的文档，不是改了扩展名的 HTML。标题、列表、表格、
  任务列表、脚注 / 尾注、链接都是 Word 原生对象；本地图片、Mermaid 图和公式烘成 PNG 嵌进文件，
  单独拷走也不会丢图。同样跟随「数学公式」开关；「视图 → Word 尾注」可切换把 GFM 脚注导出成
  页脚脚注（默认）还是文末尾注
- **导出为文章 HTML**（文件菜单）：一键复制带**内联样式**的 HTML，直接粘进微信公众号 / 知乎
  编辑器；也可保存为 `.html`。按平台规则处理外链（公众号降级为可见网址）、脚注（内联）、
  代码块（syntect 内联着色）、公式与 Mermaid（烘成图片），本地图片/内嵌图片等风险项会在
  弹窗里列出。公众号默认 PNG 公式，知乎默认 SVG
- 最近打开列表、拖放文件、`litesee 文件.md` 命令行传参
- 未保存改动在关窗 / 换文件前会拦下来确认
- **外部改动提醒**：已打开的文件若在别处被修改或删除，会提示你选择「从磁盘重新加载 /
  用我的版本覆盖 / 继续编辑」；冲突未解决时保存会再次确认，不会悄悄覆盖外部内容

**界面**
- 大纲侧栏，点击跳转到对应行（会正确识别并跳过围栏代码块里的 `#`）
- 三种布局：只看编辑 / 左右分栏 / 只看预览（⌘1 / ⌘2 / ⌘3）
- 深浅色主题（跟随系统 / 浅色 / 深色），⌘+ / ⌘- 缩放
- 窗口大小、面板宽度、偏好设置、最近文件都会记住
- **两个独立可执行程序**共用同一套代码库：
  - `litesee.exe` — 英文 / 国际版：核心编辑、预览、HTML / Word 导出；不含中文平台文章美化，
    结构上为后续加入其他西方语言留好了位置
  - `litesee-zh.exe` — 简体中文版：完整功能，额外包含源码适配、文章 HTML 导出以及
    公众号 / 知乎阅读主题
  - 两个可执行程序各自保存偏好设置，不能互相切换对方的语言界面

## 快捷键

macOS 上是 ⌘，其他平台 `Command` 对应 Ctrl。

| 键 | 作用 |
| --- | --- |
| ⌘N / ⌘O | 新建 / 打开 |
| ⌘S / ⌘⇧S | 保存 / 另存为 |
| ⌘E / ⌘⇧E | 导出为 HTML / Word 文档 |
| ⌘1 / ⌘2 / ⌘3 | 只看编辑 / 左右分栏 / 只看预览 |
| ⌘⇧O / ⌘⇧L | 大纲 / 行号 |
| ⌘⇧T | 切换配色 |
| ⌘+ / ⌘- / ⌘0 | 放大 / 缩小 / 重置 |
| ⌘Z / ⌘⇧Z | 撤销 / 重做 |
| ⌘B / ⌘I / ⌘⇧X | 加粗 / 斜体 / 删除线 |
| ⌘K / ⌘⇧C | 链接 / 行内代码 |
| ⌘⇧U / ⌘⇧P | 无序列表 / 引用 |
| ⌘⌥1 / ⌘⌥2 / ⌘⌥3 | 一 / 二 / 三级标题 |
| ⌘⌥T / ⌘⌥I / ⌘⌥F | 插入表格 / 插入图片 / 插入脚注 |
| ⌘F | 查找 |
| ⌘H | 打开查找替换栏 |
| ⌘G / ⌘⇧G | 下一个 / 上一个匹配 |

## 构建

需要 Rust **1.95 或更新**（本 crate 用了 edition 2024）。

```bash
git clone <本仓库>
cd litesee
cargo build --release
./target/release/litesee          # 英文 / 国际版
./target/release/litesee-zh       # 简体中文版
```

或者装进 `PATH`：

```bash
cargo install --path .
```

### macOS 应用包

macOS 忽略窗口级别的图标，Dock 和 Finder 只认 `.app` bundle 里 `CFBundleIconFile` 指的
`.icns`。想要图标就得打成 bundle：

```bash
packaging/build-app.sh                 # -> dist/LiteSee.app（英文 / 国际版）
EDITION=zh packaging/build-app.sh      # -> dist/LiteSee 中文版.app（简体中文版）
```

### Windows 可执行文件图标

资源管理器读的是**可执行文件自己的资源**，所以图标必须在链接期就写进 exe ——
`main.rs` 里的 `ViewportBuilder::with_icon` 只管标题栏和任务栏，没有任何运行时接口能改
exe 文件本身的图标。这件事由 `build.rs` 完成：它把 `assets/litesee.rc` 编成资源，
而那份脚本指向 `assets/AppIcon.ico`。

```powershell
cargo build --release           # target/release/litesee.exe 里已经带图标了
```

和其他图标一样，`.ico` 也是画出来的，不是手绘或从设计工具导出的：

```bash
cargo run --release --example make_icon    # 重写 assets/AppIcon.ico（macOS 上还有 .icns）
```

### Windows 发布包

```powershell
pwsh -File packaging/build-release.ps1
# -> dist/litesee-<版本>-<target>.zip      英文 / 国际版（litesee.exe）
# -> dist/litesee-zh-<版本>-<target>.zip   简体中文版（litesee-zh.exe）
```

脚本用 `--locked` 构建，发现任一 exe 里没有图标资源就拒绝打包，最后产出两个 zip 和一份
`sha256sum -c` 认的 `SHA256SUMS.txt`。macOS 的产物走 `packaging/build-app.sh`。

### Microsoft Store（MSIX）

```powershell
pwsh -File packaging/msix/build-msix.ps1 -PackageVersion 1.0.0.0
# -> dist/msix/LiteSee_<版本>_<arch>.msixupload（推荐上传）和 .msix
```

清单产品标识已预置为 `VeriToken.LiteSee` / `CN=6A789E0F-E2A4-4AA3-BF18-D79400E7AEA4` /
`VeriToken`（别的账号用 `-IdentityName` / `-Publisher` / `-PublisherDisplayName` 覆盖）。脚本按
`packaging/msix/Package.appxmanifest.in` 展开清单，为 `scale-*` / `targetsize-*` 图标集生成
`resources.pri`，调用 MakeAppx 打包并解包回读校验。提交给商店的包由 Microsoft 重签，不需要自备
代码签名证书。版本规则、本机侧载测试与提交流程见 `packaging/msix/README.md`；商店文案、图标与
隐私政策在 `packaging/store/`。`cargo run --release --example make_icon` 会同时重绘 MSIX 图标和
300×300 商店图标。

## 代码结构

```
build.rs          构建脚本：把 Windows 图标资源链进 exe（见上）
examples/
  make_icon.rs    用代码画出每个尺寸的图标：多尺寸 .ico、.icns、MSIX / 商店图标
assets/           生成出来的图标：AppIcon.ico（Windows）/ AppIcon.icns（macOS）/ PNG 母版
packaging/        macOS 应用包、Windows zip、MSIX 打包（packaging/msix）与商店素材（packaging/store）
site/             英文官网（纯静态 HTML/CSS/JS；资源在 site/assets，生成工具在 site/tools）
.github/          把 site/ 部署到 GitHub Pages 的 Actions 工作流
src/
  lib.rs            共享库：窗口选项、拖放、渲染后端、`run(edition)`
  edition.rs        版本定义：可用语言、功能集、独立偏好存储
  main.rs           `litesee.exe`（英文 / 国际版）入口
  bin/
    litesee_zh.rs   `litesee-zh.exe`（简体中文版）入口
  app.rs           应用状态机：Action 队列、主循环、快捷键表
  beautify.rs      文章美化：平台规则引擎，Markdown -> 内联样式 HTML / 告警清单
  document.rs      文档模型：磁盘 I/O、CRLF/BOM 保真、脏标记
  prefs.rs         偏好设置（serde 持久化到 eframe storage）
  i18n.rs          界面文案表（英文 / 简体中文）
  markdown.rs      纯逻辑：大纲提取、字数统计、HTML 导出
   docx.rs          纯逻辑：Markdown 事件 -> OOXML 部件 -> .docx 压缩包
  mermaid.rs       纯逻辑：按 mermaid 围栏切段、渲染与位图缓存
  math.rs          纯逻辑：LaTeX -> SVG（RaTeX）-> 贴图，公式缓存
  fonts.rs         中文字体加载
  ui/
    mod.rs         主题与样式
    menu.rs        顶部菜单栏
    editor.rs      编辑区：行号、语法高亮、查找替换栏、格式化操作
    preview.rs     预览区
    outline.rs     大纲侧栏
    status.rs      底部状态栏
    dialogs.rs     关于 / 快捷键 / 未保存确认
    find.rs        查找 / 替换的状态与匹配逻辑
tests/fixtures/    手工验收用的样本文件（见「测试」）
```

### 四个值得说明的设计

**交互分两步走。** UI 代码只往一个 `Vec<Action>` 里塞"用户想干什么"，等所有面板画完之后再统一执行。
这样菜单项和快捷键共用同一套处理逻辑，也不会在画 UI 的时候和借用检查器打架。
`SaveAndProceed` 这类动作还会往队尾追加新动作，所以处理循环是可增长的。

**行号对齐靠 galley 而不是猜。** `TextEdit::show()` 会把排好版的 `Galley` 连同它在屏幕上的位置
（`galley_pos`）一起返回，而 `Galley.rows` 里每一行都带 `pos`（相对偏移）和 `ends_with_newline`。
于是"第 N 个逻辑行画在哪个 y"可以精确算出来 —— 即使某行因为太长被软换行成了好几个屏幕行，
编号也只标在逻辑行首、**不会错位**。这个行为有单元测试钉住
（`soft_wrapped_continuation_does_not_start_a_new_line`）。

**Mermaid 只能靠自己切段。** `egui_commonmark` 没给"自定义代码块渲染"留钩子
（只开放了行内 HTML 和公式两个回调），围栏代码块一律走语法高亮。所以预览遇到 `mermaid` 围栏时
把正文按围栏切成若干段：Markdown 段仍交给它，Mermaid 段由 `merman`（纯 Rust，
不需要 Node / 浏览器 / 子进程）渲染成位图贴上去。切段是有代价的 —— 隔着围栏的语法
（比如脚注引用和脚注定义被分到两段）不会互相解析，所以只有真的出现 mermaid 围栏时才走这条路。

位图按 (源码, 深浅色, 缩放比, 底色) 缓存，只有改过的那一段会重算；而重算不便宜
（debug 构建下小图一次约半秒，大头在解析、布局和 resvg 光栅化），所以改完还要再等
250ms 才真去重画：打字期间先拿上一张图顶着，手停下来才换成新的。配色走 `merman` 的
host theme，把 egui 的页面底色和深浅色喂进去 —— 默认管线会照搬 Mermaid 的行为往根节点写
`background-color:white`，深色界面里那就是一块刺眼的白板（这个坑有单元测试钉住）。

**公式走的是 `egui_commonmark` 唯一开放的那个钩子。** `render_math_fn` 会把每个
`$...$` / `$$...$$` 的 TeX 源码递过来，`math.rs` 用 RaTeX（KaTeX 的 Rust 移植）解析 + 排版，
导出成"字形已经压平成 path"的 SVG，再交给 `resvg` 光栅化（`resvg` 本来就随 `merman` 在依赖树里）。
排版结果给的是以 em 为单位的高度和深度，所以行内公式能和周围文字落在同一条基线上；
比一行还高的公式（行内分式、大定界符）把超出部分一半往上一半往下分摊，不会去压相邻的行。
贴图按 (源码, 行内/块级, 颜色, 每 em 像素数) 缓存，文字颜色直接写进光栅而不是事后反色，
主题和缩放都在一次渲染里搞定。单个公式 release 下一次不到 1ms，所以这里没有防抖，
只有正在编辑的那一个公式会重画。

导出 HTML 走的是同一套排版：每个公式变成一段内联 `<svg>`，字形已经是 path，尺寸用 `em` 写，
所以会跟着正文字号和缩放一起变、打印也是矢量；行内公式再挂一个 `vertical-align: -<depth>em`
把基线压回去（KaTeX 输出的 HTML 也是这么干的）。基准色换成 `currentColor`，一份文件就能同时
应付深浅色；公式里显式写了 `\color{red}` 的照样是红色。导出同样跟着「视图 → 数学公式」开关走。

**Word 导出不绕 HTML。** `docx.rs` 吃的是同一条 pulldown-cmark 事件流，直接写出 WordprocessingML
部件（`document.xml` / `styles.xml` / `numbering.xml` / `footnotes.xml` / 关系表）并打进 zip，
所以表格、脚注、超链接在 Word 里都还能继续编辑。图片按文档所在目录解析，Mermaid 和公式复用
预览的纯 Rust 渲染，2 倍分辨率烘成 PNG 嵌进包里，文件单独拷走也不丢图。
「视图 → 数学公式」关掉时 `$...$` 会原样留在文字里。

## 测试

```bash
cargo test
```

- `ui/editor.rs`：在无头 `egui::Context` 里真的排一次版，验证软换行续行不编号、
  行号 y 偏移严格递增、末尾换行多出一行、中文按字符而非字节计算行列
- `ui/find.rs`：匹配查找、大小写不敏感、循环跳转、空查询；替换一处 / 全部（含多字节字符、回绕、空替换）
- `math.rs`：在无头 `egui::Context` 里真的渲染公式 —— 行内公式留在文字行内且顺序正确、
  块级公式独占一行并居中、坏 LaTeX 退回源码、第二帧复用贴图、深色主题下字形是浅色的
- `markdown.rs`：HTML 导出把公式变成内联 SVG（有深度的公式带上基线偏移）、保留显式的
  `\color{...}` 颜色、坏公式退回源码、关掉开关时 `$...$` 原样留着
- `docx.rs`：在内存里拼出 `.docx` 再读回来验证 —— 必备部件齐全、标题/列表/表格/脚注/超链接
  都是 Word 原生对象、文本正确转义、本地图片嵌入、Mermaid 与公式能烘成图片、关掉开关后
  公式源码留在正文里
- `mermaid.rs`：围栏切段（别的围栏里的 `mermaid` 不算数、没闭合的围栏、CRLF、
  切完拼回去必须和原文逐字节一致）
- `i18n.rs`：占位符替换、英文单复数选择，以及两种语言的文案表条目数必须一致
- `edition.rs`：中英文两个可执行程序的语言列表互不相交、偏好文件分开，且文章美化只在
  中文版启用（英文 / 国际版预览忽略公众号 / 知乎阅读主题）

`tests/fixtures/linetest.md` 是手工验收用的样本：每一行的文字里都写着自己应该是第几行，
打开它（`cargo run -- tests/fixtures/linetest.md`）就能用肉眼确认行号槽和正文对得上。

`tests/fixtures/article-wechat.md` 覆盖外链、本地/网络图片、脚注、表格、任务列表、公式和 Mermaid，
用来人工验收中文版的「导出为文章 HTML」：用简体中文版打开
（`cargo run --bin litesee-zh -- tests/fixtures/article-wechat.md`），走文件菜单的导出项，
复制并粘进目标平台编辑器，对照弹窗里的风险清单检查。

## 依赖

| crate | 用途 |
| --- | --- |
| `eframe` / `egui` | 原生窗口与即时模式 UI（wgpu/Metal 渲染） |
| `egui_commonmark` + `pulldown-cmark` | Markdown / GFM 渲染 |
| `merman` | Mermaid 渲染（纯 Rust：解析 + 布局 + SVG + 光栅化） |
| `ratex-parser` / `ratex-layout` / `ratex-svg` | LaTeX 公式：解析、排版、SVG 导出（KaTeX 的 Rust 移植） |
| `resvg` | 把公式 SVG 光栅化成贴图（`merman` 已经拉着同一个版本） |
| `zip` | 把 OOXML 部件打进 `.docx`（只开 deflate） |
| `base64` | 导出 Word 时解码 `data:` 形式的图片 |
| `egui_extras` | syntect 语法高亮、图片加载 |
| `rfd` | 系统原生文件对话框 |
| `skrifa` | 校验系统字体是否可解析、读取字体度量（epaint 解析失败会直接 panic） |

## 关于中文字体

egui 自带字体只有拉丁字形，中文会渲染成空白方块，所以启动时会挂一个系统中文字体做兜底。
候选按 macOS → Linux → Windows 的常见路径排列，第一个能被 `skrifa` 解析的胜出；
如果都没找到，程序照常运行（只是中文会显示成方块），不会崩。

macOS 26 上实测命中 `/System/Library/Fonts/Hiragino Sans GB.ttc`
（注意这台机器上**没有** `PingFang.ttc`，所以候选表里不能只写 PingFang）。

中文字体的 ascent 和行高通常和 egui 自带的拉丁字体差得很远（Hiragino Sans GB 行高 1.5em，
Ubuntu Light 只有 1.15em），而 epaint 混排时是"本字体 ascent + 行高差的一半"来定位基线的，
结果就是同一行里中文比英文、数字高出一截。`fonts.rs` 会读出两个字体的度量，用
`FontTweak::y_offset_factor` 把中文字形整体平移相应距离；换机器、换中文字体都会重新计算。

## 开发用截图

在没有"屏幕录制"权限的机器上也能验收渲染效果 —— egui 的截图走应用自己的帧缓冲，
不依赖系统截屏：

```bash
LITESEE_SCREENSHOT=/tmp/shot.png cargo run -- demo.md
```

程序会在界面稳定几帧后把窗口内容写成 PNG 然后自己退出。
图片是异步解码的，如果文档里挂着大图，用 `LITESEE_SCREENSHOT_FRAMES=120` 多等几帧再截。

## Windows 上的渲染后端

eframe 默认的 wgpu 后端在 Windows 上会把 **Vulkan** 也列进候选，而 wgpu 是按位顺序
枚举适配器的（Vulkan 排在 DX12 前面），于是很容易选中 Intel 核显的 Vulkan 驱动。
部分版本的 `igvk64.dll` 在建立 surface / swapchain 时会踩空指针，进程直接以
`0xc0000005 STATUS_ACCESS_VIOLATION` 退出 —— 崩在驱动 DLL 里，Rust 侧连 panic
都不会触发，日志里只有一个毫无信息量的退出码。

所以 `main.rs` 的 `pick_render_backend()` 在 Windows 上把后端固定成 **DX12**，
不参与这个抽奖。想手动指定后端时照旧可以覆盖：

```powershell
$env:WGPU_BACKEND="gl"; .\litesee.exe      # 或者 dx12 / vulkan
```

排查这类崩溃可以先看 Windows 事件查看器里的 "应用程序错误"，
"出错模块名称" 直接指出是哪个 DLL 崩的（本例是 `igvk64.dll`）。

## 许可证

[MIT](LICENSE)。
