//! 顶部菜单栏。所有条目都只是往 `actions` 里塞意图，真正的执行在 `app` 层。

use egui::containers::menu::{MenuButton, SubMenuButton};
use egui::{KeyboardShortcut, MenuBar, Ui};

use crate::app::{Action, App};
use crate::beautify::Platform;
use crate::i18n::fill;
use crate::prefs::{ArticleTheme, ViewMode};
use crate::shortcuts::{self, keys};

pub fn show(app: &mut App, ui: &mut Ui, actions: &mut Vec<Action>) {
    // 标签按平台习惯生成：macOS 是 ⌘S，Windows / Linux 是 Ctrl+S。
    let ctx = ui.ctx().clone();
    let key = |shortcut: KeyboardShortcut| shortcuts::label(&ctx, shortcut);

    // 只借用这几个字段。若在这里留着 `app` 再用，借用检查器会认为重借用冲突。
    let App {
        prefs,
        doc,
        edition,
        ..
    } = app;
    let s = prefs.language.strings();
    // 版本功能分开：文章美化（源码适配 / 文章 HTML / 公众号与知乎阅读主题）只在中文版出现。
    let article_tools = edition.has_article_beautify();

    egui::Panel::top("litesee.menu.bar").show(ui, |ui| {
        MenuBar::new().ui(ui, |ui| {
            // ---------------------------------------------------------- 文件
            MenuButton::new(s.menu_file).ui(ui, |ui| {
                if item(ui, s.item_new, &key(keys::NEW)) {
                    actions.push(Action::New);
                }
                if item(ui, s.item_open, &key(keys::OPEN)) {
                    actions.push(Action::Open);
                }
                ui.separator();
                if item(ui, s.item_save, &key(keys::SAVE)) {
                    actions.push(Action::Save);
                }
                if item(ui, s.item_save_as, &key(keys::SAVE_AS)) {
                    actions.push(Action::SaveAs);
                }
                ui.separator();
                if item(ui, s.item_export_html, &key(keys::EXPORT_HTML)) {
                    actions.push(Action::ExportHtml);
                }
                if item(ui, s.item_export_docx, &key(keys::EXPORT_DOCX)) {
                    actions.push(Action::ExportDocx);
                }
                if article_tools && item(ui, s.item_export_article, "") {
                    actions.push(Action::ExportArticleHtml);
                }
                ui.separator();

                // 最近打开（列表为空时整项置灰）。
                // 必须是 SubMenuButton：MenuButton 是给顶层菜单栏用的，
                // 在菜单里点它会触发父菜单的 CloseOnClick，整个 File 菜单直接关掉，
                // 子菜单永远出不来。
                ui.add_enabled_ui(!prefs.recent.is_empty(), |ui| {
                    SubMenuButton::new(s.item_recent).ui(ui, |ui| {
                        // clone 一份，免得边遍历边给 actions 塞东西时借用冲突
                        for path in prefs.recent.clone() {
                            let label = path
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_else(|| crate::uri::display_path(&path));
                            if ui
                                .button(label)
                                .on_hover_text(crate::uri::display_path(&path))
                                .clicked()
                            {
                                actions.push(Action::OpenPath(path));
                            }
                        }
                        ui.separator();
                        if ui.button(s.item_clear_recent).clicked() {
                            actions.push(Action::ClearRecent);
                        }
                    });
                });

                ui.separator();
                if item(ui, s.item_quit, &key(keys::QUIT)) {
                    actions.push(Action::Quit);
                }
            });

            // ---------------------------------------------------------- 编辑
            MenuButton::new(s.menu_edit).ui(ui, |ui| {
                if item(ui, s.item_bold, &key(keys::BOLD)) {
                    actions.push(Action::WrapSelection("**", "**"));
                }
                if item(ui, s.item_italic, &key(keys::ITALIC)) {
                    actions.push(Action::WrapSelection("*", "*"));
                }
                if item(ui, s.item_strikethrough, &key(keys::STRIKETHROUGH)) {
                    actions.push(Action::WrapSelection("~~", "~~"));
                }
                if item(ui, s.item_inline_code, &key(keys::INLINE_CODE)) {
                    actions.push(Action::WrapSelection("`", "`"));
                }
                if item(ui, s.item_link, &key(keys::LINK)) {
                    actions.push(Action::WrapSelection("[", "](url)"));
                }
                ui.separator();
                if item(ui, s.item_bullet_list, &key(keys::BULLET_LIST)) {
                    actions.push(Action::ToggleLinePrefix("- "));
                }
                if item(ui, s.item_blockquote, &key(keys::BLOCKQUOTE)) {
                    actions.push(Action::ToggleLinePrefix("> "));
                }
                ui.separator();
                if item(ui, s.item_heading1, &key(keys::HEADING1)) {
                    actions.push(Action::SetHeading(1));
                }
                if item(ui, s.item_heading2, &key(keys::HEADING2)) {
                    actions.push(Action::SetHeading(2));
                }
                if item(ui, s.item_heading3, &key(keys::HEADING3)) {
                    actions.push(Action::SetHeading(3));
                }
                ui.separator();
                if article_tools {
                    if item(ui, s.item_adapt_wechat, "") {
                        actions.push(Action::OpenAdaptSource(Platform::WeChat));
                    }
                    if item(ui, s.item_adapt_zhihu, "") {
                        actions.push(Action::OpenAdaptSource(Platform::Zhihu));
                    }
                    ui.separator();
                }
                if item(ui, s.item_find, &key(keys::FIND)) {
                    actions.push(Action::OpenFind);
                }
                if item(ui, s.item_replace, &key(keys::REPLACE)) {
                    actions.push(Action::OpenReplace);
                }
                if item(ui, s.item_next_match, &key(keys::FIND_NEXT)) {
                    actions.push(Action::FindStep(1));
                }
                if item(ui, s.item_prev_match, &key(keys::FIND_PREV)) {
                    actions.push(Action::FindStep(-1));
                }
            });

            // ---------------------------------------------------------- 插入
            MenuButton::new(s.menu_insert).ui(ui, |ui| {
                if item(ui, s.item_insert_table, &key(keys::INSERT_TABLE)) {
                    actions.push(Action::OpenInsertTable);
                }
                if item(ui, s.item_insert_image, &key(keys::INSERT_IMAGE)) {
                    actions.push(Action::InsertImage);
                }
                if item(ui, s.item_insert_footnote, &key(keys::INSERT_FOOTNOTE)) {
                    actions.push(Action::InsertFootnote);
                }
            });

            // ---------------------------------------------------------- 视图
            MenuButton::new(s.menu_view).ui(ui, |ui| {
                for (mode, shortcut) in [
                    (ViewMode::Editor, keys::VIEW_EDITOR),
                    (ViewMode::Split, keys::VIEW_SPLIT),
                    (ViewMode::Preview, keys::VIEW_PREVIEW),
                ] {
                    let checked = prefs.view_mode == mode;
                    if ui
                        .add(
                            egui::Button::new(mode.label(s))
                                .shortcut_text(key(shortcut))
                                .selected(checked),
                        )
                        .clicked()
                    {
                        actions.push(Action::SetView(mode));
                    }
                }
                ui.separator();

                // 阅读主题：必须是 SubMenuButton，否则点一下就把整个 View 菜单关掉
                // （和 File → Open Recent 同一个坑）。中英文版功能分开：只在中文版出现。
                if article_tools {
                    SubMenuButton::new(s.article_reading_theme).ui(ui, |ui| {
                        for theme in ArticleTheme::ALL {
                            if ui
                                .add(
                                    egui::Button::new(theme.label(s))
                                        .selected(prefs.article_theme == theme),
                                )
                                .clicked()
                            {
                                actions.push(Action::SetArticleTheme(theme));
                            }
                        }
                    });
                    ui.separator();
                }

                if ui
                    .add(
                        egui::Button::new(s.item_outline)
                            .shortcut_text(key(keys::TOGGLE_OUTLINE))
                            .selected(prefs.show_outline),
                    )
                    .clicked()
                {
                    actions.push(Action::ToggleOutline);
                }
                if ui
                    .add(
                        egui::Button::new(s.item_line_numbers)
                            .shortcut_text(key(keys::TOGGLE_LINE_NUMBERS))
                            .selected(prefs.show_line_numbers),
                    )
                    .clicked()
                {
                    actions.push(Action::ToggleLineNumbers);
                }
                if ui
                    .add(
                        egui::Button::new(s.item_wrap)
                            .shortcut_text("")
                            .selected(prefs.editor_wrap),
                    )
                    .on_hover_text(s.item_wrap_hint)
                    .clicked()
                {
                    actions.push(Action::ToggleWrap);
                }
                if ui
                    .add(
                        egui::Button::new(s.item_math)
                            .shortcut_text("")
                            .selected(prefs.render_math),
                    )
                    .on_hover_text(s.item_math_hint)
                    .clicked()
                {
                    actions.push(Action::ToggleMath);
                }
                if ui
                    .add(
                        egui::Button::new(s.item_word_endnotes)
                            .shortcut_text("")
                            .selected(prefs.word_endnotes),
                    )
                    .on_hover_text(s.item_word_endnotes_hint)
                    .clicked()
                {
                    actions.push(Action::ToggleWordEndnotes);
                }
                ui.separator();

                if ui
                    .add(
                        egui::Button::new(s.item_theme)
                            .shortcut_text(key(keys::CYCLE_THEME))
                            .selected(false),
                    )
                    .on_hover_text(fill(
                        s.item_theme_current,
                        &[("theme", prefs.theme.label(s))],
                    ))
                    .clicked()
                {
                    actions.push(Action::CycleTheme);
                }
                ui.separator();

                if item(ui, s.item_zoom_in, &key(keys::ZOOM_IN)) {
                    actions.push(Action::ZoomIn);
                }
                if item(ui, s.item_zoom_out, &key(keys::ZOOM_OUT)) {
                    actions.push(Action::ZoomOut);
                }
                if item(ui, s.item_zoom_reset, &key(keys::ZOOM_RESET)) {
                    actions.push(Action::ZoomReset);
                }
            });

            // ---------------------------------------------------------- 语言
            // 只有一个可选语言时不必显示语言菜单；英文 / 国际版以后加入其他西方语言，
            // 在 `Edition::languages` 里追加后这里会自动列出。
            if edition.languages().len() > 1 {
                MenuButton::new(s.menu_language).ui(ui, |ui| {
                    for &language in edition.languages() {
                        // 语言名各自用母语写（English / 简体中文），所以这里不套用当前语言的标签
                        let selected = prefs.language == language;
                        if ui
                            .add(egui::Button::new(language.label()).selected(selected))
                            .clicked()
                        {
                            actions.push(Action::SetLanguage(language));
                        }
                    }
                });
            }

            // ---------------------------------------------------------- 帮助
            MenuButton::new(s.menu_help).ui(ui, |ui| {
                if item(ui, s.item_shortcuts, "") {
                    actions.push(Action::Shortcuts);
                }
                if item(ui, s.item_about, "") {
                    actions.push(Action::About);
                }
            });

            // 右对齐的提示：当前文档有未保存改动
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if doc.dirty {
                    ui.label(
                        egui::RichText::new(s.unsaved_badge)
                            .small()
                            .color(ui.visuals().warn_fg_color),
                    );
                }
            });
        });
    });
}

/// 一个菜单项，带右对齐的快捷键提示。返回是否被点击。
fn item(ui: &mut egui::Ui, label: &str, shortcut: &str) -> bool {
    ui.add(egui::Button::new(label).shortcut_text(shortcut))
        .clicked()
}
