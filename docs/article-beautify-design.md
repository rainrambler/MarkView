# LiteSee 文章美化功能设计（微信公众号 / 知乎）

> 状态：设计冻结（评审结论已落实）；**P0 / P1 / P2 全部实现** · 日期：2026-11-30
> 原始交付范围为设计文档；三期实现均已按本文落地，共 120 项测试通过。
>
> **功能范围（后续变更）**：中英文版是两个独立可执行程序（`litesee.exe` / `litesee-zh.exe`）。
> 本文所述的文章美化能力（源码适配、文章 HTML 导出、公众号 / 知乎阅读主题）**只在简体中文版
> `litesee-zh.exe` 提供**；英文 / 国际版 `litesee.exe` 不显示这些菜单、预览不使用文章阅读主题，
> 相关动作也不会执行。

---

## 1. 目标与非目标

### 1.1 目标

给 LiteSee 增加一套「文章美化」能力，让一篇 Markdown 从"本地文档"变成"可直接发布到公众号 / 知乎的成品"。包含三项互相配合的功能：

| 编号 | 功能 | 一句话 |
| --- | --- | --- |
| A | **导出可粘贴 HTML** | 生成带内联样式的 HTML，通过剪贴板 HTML flavor 一键粘贴进公众号 / 知乎编辑器；同时可保存为 `.html` 兜底 |
| B | **预览区阅读主题** | 预览区新增「公众号体 / 知乎体」两套阅读版式，按目标平台的字号、颜色、栏宽展示 |
| C | **改写 Markdown 源码** | 把源码中平台不支持的语法降级/内联化，并做阅读习惯规范化，结果写回编辑器 |

三项功能共用**同一套平台规则引擎**（`PlatformRules`），区别只在输出端：HTML、预览样式、源码改写。

### 1.2 非目标

- 不做**自动上传图片**：微信素材库 / 知乎图床都需要登录态和私有接口，本功能不联网、不模拟登录。
- 不内嵌 WebView 做像素级预览：项目明确不依赖浏览器组件；HTML 预览用"结构化近似预览 + 浏览器打开确认"替代。
- 不保证各平台编辑器 sanitizer 的后续变化：所有规则都带**告警清单**和"保存为 HTML"兜底。
- 不改变现有 HTML / Word 导出（`markdown::to_html`、`docx.rs`）：那是"通用自包含文档"，本功能是"平台发布"，两者定位不同。

---

## 2. 设计依据：平台约束与读者习惯

### 2.1 平台规则对照

| 维度 | 微信公众号 | 知乎 | 对设计的约束 |
| --- | --- | --- | --- |
| 粘贴入口 | 富文本编辑器，`text/html` 剪贴板 flavor 才生效 | 富文本编辑器；也支持粘贴 Markdown 文本，但转换行为随版本变化 | 必须写 **HTML flavor**（`arboard::Clipboard::set_html`），不能只 `ctx.copy_text` 纯文本 |
| CSS | 剥离 `<style>`、`<script>`、`class`、`id`；**只保留内联 `style`** | 同样会清洗，但保留部分内联样式 | 所有样式写成 `style="..."`，不用 `var()`、`@media`、伪类 |
| 外链 | 正文内链基本被清除（仅微信域名可用，"阅读原文"单独设置） | 保留外链 | 公众号：把链接渲染成"文字 + 灰色 URL"；知乎：保留 `<a href>` |
| 图片 | 需上传到微信 CDN；`data:` URI 与本地路径粘贴后大概率丢失 | 外链图片常被抓取转存；`data:` URI 不稳定 | 提供三种图片策略，并对风险显著告警（见 4.4） |
| 脚注 / 锚点跳转 | 不支持 | 不支持原生脚注 | 一律内联化为"上标序号 + 文末注释区" |
| 代码块 | 无原生语法高亮，需 `<span style="color:...">` 烘焙颜色 | 有基础代码块样式，内联颜色更稳 | 用 syntect 生成带内联颜色的 HTML |
| 公式 | 内联 `<svg>` 可能被清洗，`currentColor` 不可靠 | 公式粘贴不保证转换 | 默认烘成 PNG `data:` URI（可用 SVG 模式，见 4.2） |
| 任务列表 | 复选框不可交互 | 不可交互 | 渲染成 `☐ / ☑` 字形 |
| 栏宽 | 编辑区约 677px | 正文约 690px | 预览主题限制内容宽度并居中 |

> 上述为经验规则而非契约；因此功能设计里**不依赖**某一条规则必然成立：每条转换都有告警，且总能"保存为 HTML"让用户自行检查。

### 2.2 中文读者阅读习惯（用于样式 token）

- 正文 15–16px，行高 1.7–1.8，段间留白而非首行缩进；
- 字色不用纯黑（`#3f3f3f` / `#121212`），降低长文疲劳；
- 中文与数字/英文之间不强制加空格（交给作者），但字距可微调；
- 标题前后留白、标题不孤立在页尾；
- 代码块等宽字体、横向滚动、行高不小于 1.5；
- 图片居中、最大宽度 100%、配图注；
- 一行不宜过长，控制栏宽在 680px 左右。

---

## 3. 总体架构

### 3.1 模块划分

新增纯逻辑模块 `src/beautify.rs`（只依赖文本与规则，不碰 UI，方便单测），内部三层：

```
                       ┌─────────────────────────────┐
   Markdown 文本  ───> │  pulldown-cmark 事件流       │
                       │  （与 markdown::to_html 同源）│
                       └──────────────┬──────────────┘
                                      │ 规则改写
                       ┌──────────────▼──────────────┐
                       │  PlatformRules（公众号/知乎） │
                       │  · 事件 → 内联样式 HTML       │
                       │  · 样式 token                │
                       │  · 降级 / 告警收集 Notice     │
                       └──────┬──────────┬────────────┘
                              │          │
              ┌───────────────┘          └────────────────┐
              ▼                                           ▼
   A: 内联 HTML 字符串                          C: 源码改写文本
   ├─ arboard set_html → 剪贴板                  （另一条独立的
   ├─ fs::write → .html                          事件/行规则通道）
   └─ Modal 内近似预览
              │
              └──> B: 预览主题读取同一份样式 token（egui Style 覆盖）
```

### 3.2 关键复用

| 已有能力 | 复用位置 | 说明 |
| --- | --- | --- |
| `pulldown-cmark 0.13` | 事件流解析 | 与 `markdown::to_html` 完全相同的 Options（表格/删除线/任务列表/脚注/数学） |
| `syntect 5.3`（需加 `html` feature） | 代码块高亮 | `syntect::html::highlighted_html_for_string` 已输出内联 `<span style="color:#...">`，正好适合公众号 |
| `math::to_html` / `math::to_png` | 公式 | SVG 模式复用 `to_html` 并把 `currentColor` 替换成目标正文色；P0 新增 `to_png`，把 RaTeX + resvg 管线直接烘成 PNG `data:` URI |
| `mermaid::to_png` | 图表 | 仓库里已有这个纯函数（白底 2 倍分辨率），P0 直接复用，无需抽取；预览侧的 `MermaidCache` 不受影响 |
| `uri::base_uri` / `image_destination` | 图片路径解析 | 相对路径按文档目录解析，规则与预览一致 |
| `markdown::escape_html` | HTML 属性转义 | `style`/`title` 等值必须转义 |

### 3.3 新增依赖

```toml
# 剪贴板写入 text/html flavor（egui 的 ctx.copy_text 只能写纯文本）
arboard = "3.7"
# syntect 的 html 输出（egui_extras 已拉入 syntect，这里只开 feature）
syntect = { version = "5.3", features = ["html"] }
```

> 注意：egui 内部也依赖 arboard；直接声明同一版本可复用，不会引入第二份实现。

### 3.4 数据结构（建议接口）

```rust
/// 目标平台
pub enum Platform { WeChat, Zhihu }

/// 导出选项（持久化到 Preferences）
pub struct ArticleExportOptions {
    pub platform: Platform,
    pub image_mode: ImageMode,   // KeepPath | InlineBase64 | PrefixWith(url)
    pub math_mode: MathMode,     // Svg | Png   （默认随平台：公众号 Png / 知乎 Svg，评审已确认）
    pub keep_raw_html: bool,     // 默认 false：原样 HTML 一律丢弃
    pub link_style: LinkStyle,   // 公众号默认 ShowUrl；知乎默认 KeepHref
}

/// 图片策略
pub enum ImageMode {
    KeepPath,                    // 保留原路径 + 告警"请先上传到平台"
    InlineBase64,                // 本地图片转 data: URI（可能丢失）
    PrefixWith(String),          // 相对路径拼公网图床前缀
}

/// 规则引擎输出：HTML + 告警清单
pub struct ArticleHtml {
    pub html: String,            // 可直接写入 text/html 剪贴板
    pub plain: String,           // alt text / 纯文本兜底
    pub notices: Vec<Notice>,    // 外链、本地图片、脚注、降级项计数
}

pub struct Notice {
    pub kind: NoticeKind,        // ExternalLink | LocalImage | DataUriImage | Footnote | MathFallback | MermaidFallback
    pub detail: String,          // "共 3 处外链，公众号正文不可点击"
    pub severity: Severity,      // Warn | Info
}
```

---

## 4. 能力 A：导出可粘贴 HTML

### 4.1 入口与交互

- **菜单**：`文件 → 导出为文章 HTML…`（新菜单项；**不配快捷键**，避免与现有 ⌘E 等冲突——评审已确认）。
- 打开 `Dialog::ExportArticle` Modal，内容自上而下：
  1. 平台切换：`公众号 / 知乎`（分段按钮）；
  2. 选项：图片策略下拉、公式模式下拉（**默认随平台：公众号 `Png` / 知乎 `Svg`**）、"保留原始 HTML"勾选；
  3. **规则命中清单**：展示 `Vec<Notice>`，例如"检测到 2 张本地图片——公众号会丢弃，请先上传"；
  4. 近似预览：**最终未做**。P1 实现的是独立的阅读主题（能力 B），不是在导出弹窗里再嵌一个
     渲染器；弹窗只显示风险清单和一句"以目标编辑器为准"的说明；
  5. 按钮：`复制到剪贴板`、`保存为 .html`、`取消`。
- 复制成功后 toast："已复制公众号 HTML，粘贴到编辑器即可；检测到 2 处风险，详见清单。"

### 4.2 事件 → HTML 改写规则

核心是对 `Parser::new_ext` 的事件做一次 `flat_map`（`Start` 变成带内联样式的 `Event::Html`，`End` 变成闭合标签的 `Event::Html`），最后交给 `html::push_html`。每种标签的样式来自 §4.3 的 token 表。

| Markdown / 事件 | 公众号 HTML | 知乎 HTML | 说明 |
| --- | --- | --- | --- |
| 段落 `Start(Paragraph)` | `<p style="font-size:15px;line-height:1.75;margin:0 0 1em;color:#3F3F3F;letter-spacing:.5px;">` | 同结构，色值/行高换知乎 token | 不用 `<div>`，`<p>` 在两平台都稳 |
| `Heading H1..H6` | `<h2 style="font-size:18px;font-weight:bold;border-left:4px solid #07C160;padding-left:8px;margin:1.6em 0 .6em;">`（H1 降级为 H2） | 保留 `h1..h6`，H1 20px、H2 18px，底部 1px 边框 | 公众号正文 H1 常被平台样式接管，故降级 |
| `Strong` / `Emphasis` / `Strikethrough` | `<strong>` / `<em style="font-style:italic;">` / `<del style="color:#888;">` | 同 | `del` 纯灰即可 |
| `Link`（外链） | `<span style="color:#576B95;">文字</span><span style="font-size:12px;color:#999;">（https://…）</span>` | `<a href="…" style="color:#0066FF;text-decoration:none;">文字</a>` | 用链接栈记录 `dest_url`，在 `End(Link)` 追加 URL |
| `Image` | `<figure style="margin:1.2em 0;"><img src="…" style="width:100%;max-width:100%;height:auto;display:block;margin:auto;"><figcaption style="font-size:12px;color:#999;text-align:center;">alt</figcaption></figure>` | 同结构 | 路径策略见 §4.4；跳过事件的 alt `Text` 避免重复 |
| `CodeBlock` | `<pre style="background:#F7F7F7;border:1px solid #E5E5E5;border-radius:4px;padding:12px;overflow:auto;font-size:13px;line-height:1.5;"><code>` + syntect 内联 span + `</code></pre>` | 同，底色 `#F6F6F6` | syntect HTML 自带内联颜色；只把最外层 `<pre class=...>` 换成我们的 `<pre style=...>` |
| `Code`（行内） | `<code style="background:#F7F7F7;padding:2px 5px;border-radius:3px;font-size:13px;">` | 同 | — |
| `Blockquote` | `<blockquote style="border-left:4px solid #E5E5E5;padding-left:12px;color:#888;margin:1em 0;">` | 左边框 `#EBEBEB`，色 `#8590A6` | 告警框（GFM `> [!NOTE]`）也走这里，并加"提示："前缀 |
| `Table(Vec<Alignment>)` | `<table style="border-collapse:collapse;width:100%;font-size:14px;">`，`th/td` 各带 `border:1px solid #E5E5E5;padding:6px 10px;`，按对齐补 `text-align:` | 同，边框 `#EBEBEB` | 从 `Tag::Table` 的 alignment 向量按列取，存进转换器状态 |
| `TaskListMarker(bool)` | `<span style="color:#07C160;">☑</span>` / `☐` | `<span style="color:#0066FF;">☑</span>` / `☐` | 不可交互，只呈现状态 |
| `FootnoteReference` + `FootnoteDefinition` | 两遍解析：第一遍收集定义并渲染成 HTML 片段；第二遍把引用替换为 `<sup style="color:#576B95;">1</sup>`，文末追加 `<section style="border-top:1px solid #E5E5E5;padding-top:8px;font-size:12px;color:#888;">1. …</section>` | 同 | 平台无脚注原生支持；必须内联 |
| `InlineMath` / `DisplayMath` | `MathMode::Png`：`<img src="data:image/png;base64,…" style="vertical-align:middle;">`；`Svg`：`math::to_html` 的产物但把 `currentColor` 替换为正文色 | 默认 `Svg`（知乎对内联 SVG 更宽容），失败退回 PNG | 复用 §3.2；公式源码放 `aria-label` |
| mermaid 围栏 | `mermaid::to_png` → `<figure><img src="data:image/png;base64,…"><figcaption>Mermaid 图</figcaption></figure>` | 同 | 失败则退回 `<pre>` 显示源码并记 Notice |
| `Event::Html` / `InlineHtml` | 默认丢弃 | 默认丢弃 | `keep_raw_html` 打开时保留；防止平台清洗造成不可预期结果 |

**实现要点**

- 两遍解析：pass 1 收集脚注定义（内容是嵌套事件，用 `html::push_html` 单独渲染成片段）；pass 2 做主转换。
- 链接、表格对齐、图片 alt 都要在转换器里放一个小的状态栈；`End` 事件必须成对消费，避免标签错位。
- 所有写入 `style` / `src` / `title` 的值先过 `markdown::escape_html`。
- Mermaid / 公式渲染失败**不能让整篇导出失败**，降级为源码文本 + Notice。

### 4.3 样式 token（硬编码常量，不进 `<style>`）

| Token | 公众号 | 知乎 |
| --- | --- | --- |
| 正文字号 / 行高 | 15px / 1.75 | 15px / 1.67 |
| 正文色 | `#3F3F3F` | `#121212` |
| 字距 | `.5px` | `normal` |
| 段间距 | `1em` | `1em` |
| 链接 / 强调色 | `#576B95` | `#0066FF` |
| 品牌色（标题左边框、任务勾选） | `#07C160` | `#0066FF` |
| 代码底 / 边框 | `#F7F7F7` / `#E5E5E5` | `#F6F6F6` / `#EBEBEB` |
| 弱化文字 | `#888888` | `#8590A6` |
| 内容栏宽 | 677px | 690px |

token 定义成 `pub struct StyleTokens` 的常量实例；能力 B 预览主题读同一份 token，保证"预览 ≈ 导出"。
**P0/P1 不开放自定义 token**（评审已确认）：用户只能选平台，样式由平台默认值收敛；自定义样式留待后续评估。

### 4.4 图片与外链策略（风险最大的部分）

**图片路径解析顺序**（对准 `uri::base_uri`）：

1. `http(s)://` / `data:` → 直接采用；
2. 本地相对路径 → 按 `doc.dir()`（未保存则当前目录）拼成绝对路径；
3. 按 `ImageMode` 处理：
   - `KeepPath`（公众号默认）：保留原路径，Notice 提示"公众号会丢弃本地路径，请先上传到素材库/图床"；
   - `InlineBase64`：读文件 → base64 `data:` URI，Notice 提示"部分版本会清除 data URI 图片"；
   - `PrefixWith(url)`：把相对路径拼到用户填的图床前缀后，适合已自备图床的用户。

**外链**：公众号模式统一降级为可见 URL（§4.2）；知乎模式保留 `<a>`。**不**帮用户写"阅读原文"——那是公众号后台的独立字段。

### 4.5 写入剪贴板

```rust
let mut clip = arboard::Clipboard::new()?;
clip.set_html(article.html.clone(), Some(article.plain.clone()))?;
```

- `set_html` 同时写 `text/html` flavor 和纯文本 alternative；平台编辑器粘贴时取 HTML flavor，其它场景（如聊天框）取纯文本。
- 失败时降级：`ctx.copy_text(article.plain)` + error toast，并提示改用"保存为 .html"。
- `Clipboard` 实例只在本次复制调用内存活；Windows / macOS 上不需要额外的消息循环持有（arboard 内部处理），Linux X11 下由 arboard 自身管理 selection 生命周期。
- 单测不碰系统剪贴板：只测 `ArticleHtml` 的 HTML 字符串与 `notices`；剪贴板调用留在 app 层，人工验收。

### 4.6 告警清单

导出 Modal 里始终展示 `notices`，按严重度排序。至少覆盖：

- `ExternalLink { count }`：公众号模式下不可点击；
- `LocalImage { count }`：需上传；
- `DataUriImage { count }`：可能丢失；
- `Footnote { count }`：已内联；
- `MathFallback { count }` / `MermaidFallback { count }`：渲染失败，留源码；
- `RawHtmlDropped { count }`：`keep_raw_html == false` 时。

清单的作用是**让用户知情**，不阻断导出；导出按钮永远可用。

---

## 5. 能力 B：预览区阅读主题

### 5.1 已确认的 API 事实（设计前提）

- `egui_commonmark 0.26` 的 `CommonMarkViewer` builder **没有主题 / 字号 API**（只有 `default_width` / `max_image_width` / `default_implicit_uri_scheme` / `render_math_fn` / `enable_scroll_to_heading`）。
- 其渲染后端 `egui_commonmark_backend 0.26` 的 `Style::to_richtext` 用 `ui.style().text_styles[Heading]` 与 `[Body]` 两端值**线性插值**出 H1–H6 字号（源码 `misc.rs`）。
- 代码块底色读 `ui.visuals().code_bg_color`；`Ui::style_mut()` 与 `Ui::scope()` 在 egui 0.37 可用。

结论：主题通过**局部覆盖 egui Style** 实现，不需要 fork 渲染器。

### 5.2 主题枚举与持久化

```rust
// prefs.rs
pub enum ArticleTheme { Default, WeChat, Zhihu }   // #[serde(default)] 字段
```

- `Preferences` 新增 `article_theme: ArticleTheme`，默认值 `Default`（老配置文件反序列化安全）；
- `View → 阅读主题` 子菜单，三项带选中标记；`Action::SetArticleTheme(ArticleTheme)`；
- 与 `AppTheme`（深浅色）正交：主题只改字号/色值/宽度，深浅色仍由 `AppTheme` 决定；公众号/知乎的 token 在深色模式下由 `Color32::gamma_multiply` 或 light/dark 两套 token 取值，避免白底黑字割裂。

### 5.3 实现方式

在 `ui::preview::show` 内、创建 `CommonMarkViewer` 之前，包一层：

```rust
ui.scope(|ui| {
    let t = tokens(theme, dark_mode);
    ui.style_mut().text_styles.insert(TextStyle::Body, FontId::proportional(t.body_px));
    ui.style_mut().text_styles.insert(TextStyle::Heading, FontId::proportional(t.heading_px));
    ui.style_mut().visuals.text_color = t.fg;
    ui.style_mut().visuals.code_bg_color = t.code_bg;
    // 内容栏宽限制到 677/690 并居中：Frame inner_margin + max_width
    ...
});
```

- 标题字号会由后端的插值公式自动跟随，不必逐级别设置；
- 图片最大宽度继续用 `max_image_width(content_width)`，`content_width` 取 `min(可用宽度 - 2*PAD_X, 栏宽)`；
- 主题切换只影响预览区，`TextEdit` 编辑器保持编辑器自己的字体设置。

### 5.4 已知限制（必须在设计里讲清楚）

| 限制 | 原因 | 处理方式 |
| --- | --- | --- |
| **段间距不可单独调** | `egui_commonmark` 用显式换行排版，不读 `style.spacing`，也没有段落 widget | 主要靠字号/行高/栏宽/颜色达成观感；需要精确段距时用能力 C 的"空行规范化"改源码后预览 |
| **行高不可直接设** | egui 没有全局 line-height token | 用较大字号 + 段间空行近似；不伪造行距 |
| **不是像素级还原** | 不内嵌 WebView | Modal 里标注"近似预览"，以"保存 .html → 浏览器"为准 |

### 5.5 测试

- 无头 `egui::Context` 渲染三档主题，断言 `Shape::Text` 的字号/颜色发生变化；
- 断言切换主题后 `content_width` 不超过对应栏宽；
- 偏好设置往返：序列化 → 反序列化后 `article_theme` 保持，老配置（缺字段）落到 `Default`。

---

## 6. 能力 C：改写 Markdown 源码

### 6.1 交互

- **菜单**：`编辑 → 适配为公众号文章…` / `适配为知乎文章…`；
- 打开 `Dialog::AdaptSource` Modal：显示规则开关（默认只开安全项）、将要执行的变更计数（"外链内联 3 处、脚注内联 1 处、空行规范化 5 处"）、以及**前若干条变更的 diff 预览**；
- 点"应用"后：
  ```rust
  app.doc.text = rewritten;   // 与 ui::editor::apply 同款路径
  app.touch();
  app.focus_editor = true;
  ```
- 撤销：**不做可撤销**（评审已确认）。现有格式化操作（加粗等）也是直接改 `doc.text`，行为一致；因此不做 `TextEditState` 层的提交逻辑，改写前用 Modal 的 diff 预览让用户确认。

### 6.2 改写规则

**通用（两个平台都做，阅读习惯）**

| 规则 | 说明 | 默认 |
| --- | --- | --- |
| 连续 3+ 空行压成 1 个 | 避免粘贴后多余空白 | 开 |
| 标题 / 代码块 / 表格前后保证 1 个空行 | 保证平台解析器正确分块 | 开 |
| 围栏语言标签规范化（`rust` → 保留原样，仅记录大小写提示） | 与 `RenderSource` 的别名表保持一致；源码本身不强制改 | 关 |
| 行尾双空格 hard break → 段落换行 | 长文更适合平台阅读 | 关（激进项） |
| 中文段落按句号分段 | 可能改变语义 | **不提供** |

**公众号专属**

| 规则 | 示例 |
| --- | --- |
| 外链内联 | `[最佳实践](https://a.com/x)` → `最佳实践（https://a.com/x）` |
| 脚注内联 | `[^1]` + `[^1]: 说明` → `说明`（就地或文末"注："段） |
| 告警框降级 | `> [!NOTE]\n> 内容` → `> **提示：** 内容` |
| 锚点链接降级 | `[见下文](#sec)` → `见下文` |
| H1 → H2 | `# 标题` → `## 标题`（可关） |
| 相对图片 | 不改文本，产出 Notice："请先上传到公众号素材库" |
| `==高亮==` → `**加粗**` | 若文档里出现非标准高亮语法 |

**知乎专属**

| 规则 | 示例 |
| --- | --- |
| 脚注内联 | 同上（知乎编辑器无原生脚注） |
| 公式提示 | `$x^2$` 保留，但 Notice 提示"知乎粘贴不保证转换公式，建议用『导出 HTML』里的 PNG 图片替代" |
| 相对图片 | Notice："知乎会尝试抓取外链图片，本地路径需先上传" |
| H1 保留 | 知乎文章标题通常由平台单独设置，可选降级为 H2（默认关） |

### 6.3 不改写的内容（硬约束）

- 围栏代码块 / 缩进代码块**内部**的任何字符；
- 行内代码 `` `...` `` 内部；
- URL、图片目标、链接标题内部；
- HTML 注释 `<!-- -->`；
- 换行风格与 BOM：`Document` 在内存里已把 CRLF 归一为 LF、剥掉 BOM，保存时原样恢复（见 `document.rs`），所以改写函数只处理 LF 文本即可，不能额外写 `\r\n`。

### 6.4 实现建议

- `rewrite_source(text, &RewriteOptions) -> RewriteResult { text, diff_count, notices }`，纯函数；
- 用**行状态机**（与 `markdown::outline` / `mermaid::split` 相同的围栏判定函数，建议抽公共 helper）逐行处理，避免正则误伤代码块；
- 每条规则返回是否命中，累加 `diff_count` 用于 Modal 展示；
- 规则互相作用的顺序固定：围栏保护 → 链接/脚注 → 空行 → 标题降级。

---

## 7. 需要改动的文件清单

| 文件 | 改动 |
| --- | --- |
| `src/beautify.rs`（新） | `PlatformRules`、事件改写、样式 token、`ArticleHtml` / `Notice`、源码改写纯函数 |
| `src/mermaid.rs` | **不改 P0**：`to_png` 已存在，直接复用；`show` 的缓存/防抖路径保持原样 |
| `src/math.rs` | P0 新增 `to_png`（RaTeX + resvg → PNG + 基线深度），供公众号公式模式使用 |
| `src/app.rs` | P0：`Action::{ExportArticleHtml, CopyArticleHtml, SaveArticleHtml}`、`Dialog::ExportArticle`、剪贴板 / 保存处理；P1/P2 的动作后续再加 |
| `src/ui/menu.rs` | P0：`文件` 加"导出为文章 HTML…"；P1：`视图` 加"阅读主题"子菜单；P2：`编辑` 加平台适配两项 |
| `src/ui/dialogs.rs` | P0：`ExportArticle` Modal；P2 ✅：`AdaptSource` Modal（规则开关 + 变更预览） |
| `src/ui/preview.rs` | P1 ✅：用 `ui.scope` + token 覆盖字号/字色/代码底色；677/690px 居中栏宽 |
| `src/ui/editor.rs` | P2 ✅：新增 `replace_all`，沿用既有 `apply` 路径写回正文 |
| `src/prefs.rs` | P1 ✅：`article_theme`（serde default）；导出/适配选项只留在 Modal 状态里，不持久化 |
| `src/i18n.rs` | P0：中英双语文案（条目数一致性测试会自动校验） |
| `src/shortcuts.rs` | **不改**（评审确认不配快捷键） |
| `Cargo.toml` | P0：`arboard = "3.7"`、`syntect = { version = "5.3", features = ["html"] }` |
| `README.zh-CN.md` / `README.md` | P0：功能、依赖与代码结构更新 |
| `tests/fixtures/article-wechat.md` | P0 新增：外链/图片/脚注/公式/mermaid/表格的人工验收样本 |

---

## 8. 测试计划

### 8.1 单元测试（`beautify.rs`）

- 段落 / 标题 / 表格 / 任务列表 / 代码块 → HTML 断言：`style=` 存在、`class=` 不存在（公众号模式）；
- 外链：公众号模式 HTML 含可见 URL 且无 `href=`；知乎模式含 `href=`；
- 脚注两遍解析：引用变上标、文末出现注释区、定义不再留在正文；
- 图片三种模式：`KeepPath` 保留原串、`InlineBase64` 得到 `data:image/png;base64,`、前缀模式拼接正确；
- 公式：`MathMode::Svg` 不含 `currentColor`、`MathMode::Png` 含 `data:image/png;base64,`；坏公式退回源码 + Notice；
- 代码块：多色 `<span style="color:` 存在（证明 syntect 内联高亮生效）；
- 原始 HTML 默认被丢弃；打开 `keep_raw_html` 后保留；
- 源码改写：不碰围栏代码块内部 / 行内代码 / URL；CRLF 文档改写后仍是 LF（由 `Document` 恢复）；连续空行压缩；H1→H2 可关。

### 8.2 UI / 集成测试

- `i18n.rs` 双语文案条目数一致（已有测试）；
- `prefs.rs` 往返 + 老配置缺字段默认；
- `preview.rs` 无头渲染：三档主题的字号/颜色/宽度可区分；
- `app.rs` 菜单动作测试沿用现有 `run_ui` 手法，验证新菜单项发出正确 `Action`；
- 截图钩子：`LITESEE_SCREENSHOT=...` 对三档主题各截一张，人工验收。

### 8.3 人工验收矩阵

| 文档内容 | 公众号模式 | 知乎模式 |
| --- | --- | --- |
| 外链 | URL 可见、不可点 | 可点 |
| 本地图片 | 告警清晰、复制后不出现破图误导 | 告警提示上传 |
| 脚注 | 上标 + 文末注释，无残留 `[^1]` | 同 |
| mermaid / 公式 | PNG 清晰、不丢图 | SVG / PNG 均可 |
| 表格 / 代码块 / 任务列表 | 内联样式生效、无 `class` | 同 |

---

## 9. 风险与取舍

| 风险 | 取舍 |
| --- | --- |
| 平台 sanitizer 随时变化，内联样式也可能被改 | 所有转换带 Notice；"保存 .html" 永远可用；文档注明"以平台编辑器为准" |
| `text/html` 剪贴板在部分环境不可用（Wayland / 远程桌面） | `set_html` 失败降级 `ctx.copy_text(plain)` + 明确错误 toast |
| 公众号会丢弃 `data:` 图片 | 图片默认 `KeepPath` + 告警；`InlineBase64` 作为"尽力而为"选项而非默认 |
| SVG 公式 / mermaid 被清洗 | 默认 PNG；PNG 也是 `data:` URI，因此同样受图片风险约束 → 清单里单列 |
| 预览主题段距/行高受限 | 明确写成限制，不夸大；需要精确排版走源码改写 + HTML 导出 |
| 源码改写可能改变语义 | 激进项默认关闭；围栏/行内代码/URL 受保护；改写前给 diff 预览 |
| 直接改 `doc.text` 可能不进 TextEdit 撤销栈 | 评审确认不做可撤销；与现有格式化操作行为一致，靠改写前的 diff 预览降低误操作风险 |

---

## 10. 分期建议

| 阶段 | 内容 | 价值 |
| --- | --- | --- |
| **P0 ✅ 已完成** | 规则引擎 + 能力 A（复制 HTML / 保存 .html / 告警清单） | 已落地：`beautify.rs`、导出弹窗、i18n、菜单、README 与验收样本，107 项测试全绿 |
| **P1 ✅ 已完成** | 能力 B（阅读主题） | 已落地：`ArticleTheme` 持久化、`视图 → 阅读主题` 子菜单、`ui.scope` 局部覆盖 egui Style、677/690px 居中栏宽、深浅色 token；新增 5 项测试 |
| **P2 ✅ 已完成** | 能力 C（源码改写） | 已落地：`RewriteOptions` 行状态机（围栏/行内代码/注释保护）、公众号/知乎两套默认规则、规则开关 + 变更预览弹窗、编辑器整篇替换；新增 8 项测试 |

每一期都独立可交付、独立可测；P1/P2 不阻塞 P0 上线。

---

## 11. 评审结论（已确认）

| 议题 | 结论 | 落实位置 |
| --- | --- | --- |
| 给 `导出 / 适配` 配快捷键 | **不配** | §4.1、§7（`shortcuts.rs` 不改） |
| 源码改写可撤销 | **不做**；不做 `TextEditState` 提交逻辑，靠 Modal diff 预览防误操作 | §6.1、§9 |
| 开放自定义样式 token | **P0/P1 不开放**；只用平台默认值，自定义留待后续 | §4.3 |
| `MathMode` 默认值 | 公众号 **`Png`**、知乎 **`Svg`** | §3.4、§4.1、§4.2 |

无剩余待定项，设计冻结，可进入实现排期。
