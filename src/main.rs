// 英文 / 国际版入口，构建为 `litesee.exe`。
//
// 中文版是另一个独立可执行程序：`src/bin/litesee_zh.rs`（`litesee-zh.exe`）。
//
// Windows 上不要那个多余的控制台窗口：Rust 默认按 `CONSOLE` 子系统链接（PE 头里的
// Subsystem 字段 = 3），GUI 程序会先弹一个黑框。改成 `WINDOWS` 子系统后系统只创建
// GUI 窗口。这是链接期开关，只能在二进制 crate 根用属性写；库 `lib.rs` 里的两个
// 入口都各自带上这一行。
#![windows_subsystem = "windows"]

//! LiteSee 英文 / 国际版（`litesee.exe`）。
//!
//! 用法：
//!     litesee              打开空文档
//!     litesee 笔记.md       直接打开指定文件
//!
//! 中文版见 `src/bin/litesee_zh.rs`；两个可执行程序共用 `src/lib.rs`。

fn main() -> Result<(), eframe::Error> {
    litesee::run(litesee::Edition::International)
}
