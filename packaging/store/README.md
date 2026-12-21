# Microsoft Store 商店素材

提交前把这里的文件传到 Partner Center 的 **Store listing** 页面对应位置。文案见
`listing.en-US.md` / `listing.zh-CN.md`；打包与上传流程见 `../msix/README.md`。

## 素材清单

| Partner Center 字段 | 文件 | 规格 | 必需 |
| --- | --- | --- | --- |
| App tile icon（1:1，300 × 300） | `AppTileIcon_300x300.png` | PNG，300 × 300，25 KB | 推荐（MSIX 应用可省略，商店会改用包内图标） |
| 桌面截图 | `../../assets/screenshots/app.png` | PNG，3840 × 2520，1.3 MB | **必需至少 1 张**；建议 4 张以上，最多 10 张 |
| 16:9 Super hero art | 无（可选） | 1920 × 1080 或 3840 × 2160 PNG；不要有文字、应用界面或设备图 | 可选；有预告片时更建议提供 |
| 预告片缩略图 | 无（可选） | 1920 × 1080 PNG，每个预告片一张 | 可选 |

`AppTileIcon_300x300.png` 由 `cargo run --release --example make_icon` 和 MSIX 图标一起用代码
渲染，不要手改。

### 截图要求（Microsoft Learn，2026 年核对）

- PNG（不接受 JPEG），横屏或竖屏均可，单张不超过 50 MB。
- 桌面截图不小于 **1366 × 768**，支持 4K（3840 × 2160）。
- 桌面截图至少 1 张；Microsoft 建议每个支持的设备家族至少 4 张，最多 10 张（桌面）；
  桌面截图也会展示在 Surface Hub 上。
- 关键画面和文字放在上方 2/3；不要自己加 Logo、图标或营销文字；避免极亮/极暗底色和强对比
  条纹。
- 每个列表语言需要分别上传截图，即使图片相同；说明文字每条 ≤ 200 字符。
- 目前仓库里的 `assets/screenshots/app.png` 是一张 3840 × 2520 的真实截图（300% 显示缩放下
  1280 × 840 逻辑窗口），满足"不小于 1366 × 768、PNG、≤ 50 MB"。它只有一张；建议再补几张
  不同场景（预览含 Mermaid / 公式、深色主题、导出菜单等）的 16:9 截图提高转化。

### 追加截图

应用自带截图钩子，不需要录屏权限：启动后渲染几帧，把窗口内容写成 PNG 然后退出。

```powershell
# 先把窗口调到至少 1366×768（建议 1920×1080）并让它记住尺寸；带图片的文档给足解码帧数
$env:LITESEE_SCREENSHOT = "$PWD\shot-mermaid.png"
$env:LITESEE_SCREENSHOT_FRAMES = '120'
cargo run --release --bin litesee-zh -- tests/fixtures/article-wechat.md
Remove-Item Env:LITESEE_SCREENSHOT, Env:LITESEE_SCREENSHOT_FRAMES
```

截图尺寸 = 窗口物理像素（逻辑尺寸 × 系统显示缩放）。若在 100% 缩放下窗口只有 1280 × 840，
先把窗口拉宽到至少 1366 像素（窗口尺寸会被记住），或者直接用现有 `app.png`。

各截图建议的说明文字（英文 / 中文）：

| 场景 | Caption (en-US) | 说明文字（zh-CN） |
| --- | --- | --- |
| 当前 `app.png` | Split view with the outline sidebar, syntax-highlighted Markdown source and live preview. | 分栏视图：大纲侧栏、带语法高亮的 Markdown 源码与实时预览。 |
| 公式与 Mermaid（可补拍） | Mermaid diagrams and LaTeX math rendered natively in the live preview. | 实时预览中原生渲染的 Mermaid 图表与 LaTeX 公式。 |
| 深色主题（可补拍） | Dark theme with a focused Markdown document. | 深色主题下专注写作的 Markdown 文档。 |

## 填写顺序建议

1. 先用 `listing.zh-CN.md` 或 `listing.en-US.md` 填 **描述 / 功能 / 搜索词**。
2. 上传 **截图** 和 **300 × 300 图标**（每个语言各传一次）。
3. 系统要求在 **System requirements** 里粘贴对应段落。
4. 把 `privacy-policy.md` 托管为公开页面（例如仓库 Pages 或项目主页），URL 填到隐私政策字段。
5. 认证备注（`runFullTrust` 用途 + 测试步骤）粘到 **Notes for certification**。
