// 简体中文版入口，构建为 `litesee-zh.exe`。
//
// 英文 / 国际版是另一个独立可执行程序：`src/main.rs`（`litesee.exe`）。
//
// 和英文版一样用 `WINDOWS` 子系统，双击时不出现多余的控制台窗口。
#![windows_subsystem = "windows"]

//! LiteSee 简体中文版（`litesee-zh.exe`）。
//!
//! 与英文 / 国际版共用库代码（`src/lib.rs`），但功能集分开：中文版包含源码适配、
//! 文章 HTML 导出和公众号 / 知乎阅读主题；英文 / 国际版不包含这些工具。
//!
//! 用法：
//!     litesee-zh              打开空文档
//!     litesee-zh 笔记.md       直接打开指定文件

fn main() -> Result<(), eframe::Error> {
    litesee::run(litesee::Edition::Chinese)
}
