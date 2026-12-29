//! 弹窗：关于、快捷键速查、以及"有未保存改动"的确认框。

use egui::{Context, Modal, RichText, Ui};

use crate::app::{
    Action, AdaptSourceState, AfterDiscard, App, Dialog, ExportArticleState, ExternalChoice,
    InsertTableState,
};
use crate::beautify::{ImageMode, MathMode, NoticeKind, Platform};
use crate::document::DiskConflict;
use crate::i18n::{Strings, fill};
use crate::insert::TableAlign;
use crate::shortcuts::fill_keys;

pub fn show(app: &mut App, ctx: &Context, actions: &mut Vec<Action>) {
    match app.dialog.clone() {
        Dialog::None => {}
        Dialog::About => {
            if about(app, ctx) {
                app.dialog = Dialog::None;
            }
        }
        Dialog::Shortcuts => {
            if shortcuts(app, ctx) {
                app.dialog = Dialog::None;
            }
        }
        Dialog::Discard { then } => match discard(app, ctx, &then) {
            Choice::None => {}
            Choice::Cancel => app.dialog = Dialog::None,
            // 先保存，保存成功后再继续原来那件事
            Choice::SaveAndProceed => actions.push(Action::SaveAndProceed(then)),
            Choice::Discard => {
                app.dialog = Dialog::None;
                actions.push(then.force_action());
            }
        },
        Dialog::ExternalChange { conflict, saving } => {
            if let Some(choice) = external_change(app, ctx, conflict, saving) {
                app.dialog = Dialog::None;
                actions.push(Action::ResolveExternal(choice));
            }
        }
        Dialog::InsertTable(mut state) => match insert_table(app, ctx, &mut state) {
            TableChoice::None => app.dialog = Dialog::InsertTable(state),
            TableChoice::Cancel => app.dialog = Dialog::None,
            TableChoice::Insert => {
                app.dialog = Dialog::None;
                actions.push(Action::InsertTable(state.rows, state.cols, state.align));
            }
        },
        Dialog::ExportArticle(mut state) => match export_article(app, ctx, &mut state) {
            ArticleChoice::None => app.dialog = Dialog::ExportArticle(state),
            ArticleChoice::Cancel => app.dialog = Dialog::None,
            ArticleChoice::Copy => actions.push(Action::CopyArticleHtml),
            ArticleChoice::Save => actions.push(Action::SaveArticleHtml),
        },
        Dialog::AdaptSource(mut state) => match adapt_source(app, ctx, &mut state) {
            AdaptChoice::None => app.dialog = Dialog::AdaptSource(state),
            AdaptChoice::Cancel => app.dialog = Dialog::None,
            AdaptChoice::Apply => actions.push(Action::AdaptSource),
        },
    }
}

/// 「适配源码」弹窗的操作结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AdaptChoice {
    None,
    Cancel,
    Apply,
}

fn adapt_source(app: &mut App, ctx: &Context, state: &mut AdaptSourceState) -> AdaptChoice {
    let s = app.prefs.language.strings();
    let platform = state.options.platform;
    let platform_label = match platform {
        Platform::WeChat => s.article_platform_wechat,
        Platform::Zhihu => s.article_platform_zhihu,
    };
    // 弹窗开着时每帧都会重画；结果按正文版本和规则缓存，选项变了才重写全文。
    let result = app.cached_rewrite(&state.options);
    let mut choice = AdaptChoice::None;

    let response = Modal::new(egui::Id::unique("litesee.dialog.adapt_source")).show(ctx, |ui| {
        ui.set_max_width(560.0);
        ui.heading(fill(s.adapt_title, &[("platform", platform_label)]));
        ui.add_space(8.0);

        ui.label(RichText::new(s.adapt_options).strong());
        ui.checkbox(
            &mut state.options.normalize_blank_lines,
            s.adapt_normalize,
        );
        ui.checkbox(&mut state.options.inline_footnotes, s.adapt_inline_footnotes);
        ui.checkbox(&mut state.options.highlight_to_strong, s.adapt_highlight);
        if platform == Platform::WeChat {
            ui.checkbox(&mut state.options.inline_links, s.adapt_inline_links);
            ui.checkbox(&mut state.options.downgrade_alerts, s.adapt_alert);
            ui.checkbox(&mut state.options.demote_h1, s.adapt_demote_h1);
        }

        ui.add_space(10.0);
        ui.label(RichText::new(fill(
            s.adapt_changes,
            &[("n", &result.changes.to_string())],
        )).strong());

        if !result.notices.is_empty() {
            ui.label(RichText::new(s.article_notices).strong());
            for notice in &result.notices {
                ui.horizontal(|ui| {
                    ui.label("·");
                    ui.label(fill(
                        notice_text(notice.kind, s),
                        &[("n", &notice.count.to_string())],
                    ));
                });
            }
        }

        if !result.samples.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new(s.adapt_preview_title).strong());
            for sample in &result.samples {
                ui.label(RichText::new(clip(&sample.before, 90)).small().weak());
                ui.label(RichText::new(format!("→ {}", clip(&sample.after, 90))).small());
            }
        } else if result.changes == 0 {
            ui.label(RichText::new(s.adapt_no_changes).small().weak());
        }

        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.button(s.adapt_apply).clicked() {
                choice = AdaptChoice::Apply;
            }
            if ui.button(s.article_cancel).clicked() {
                choice = AdaptChoice::Cancel;
            }
        });
    });

    if choice != AdaptChoice::None {
        return choice;
    }
    if response.should_close() {
        return AdaptChoice::Cancel;
    }
    AdaptChoice::None
}

/// 变更预览里把长行截短，避免弹窗被一条超长链接撑爆。
fn clip(text: &str, max_chars: usize) -> String {
    let mut out: String = text.chars().take(max_chars).collect();
    if text.chars().count() > max_chars {
        out.push('…');
    }
    out
}

/// 「导出文章 HTML」弹窗的操作结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArticleChoice {
    None,
    Cancel,
    Copy,
    Save,
}

fn export_article(app: &mut App, ctx: &Context, state: &mut ExportArticleState) -> ArticleChoice {
    let s = app.prefs.language.strings();
    let mut choice = ArticleChoice::None;

    let response = Modal::new(egui::Id::unique("litesee.dialog.export_article")).show(ctx, |ui| {
        ui.set_max_width(520.0);
        ui.heading(s.article_title);
        ui.add_space(8.0);

        ui.label(s.article_platform);
        ui.horizontal(|ui| {
            for (platform, label) in [
                (Platform::WeChat, s.article_platform_wechat),
                (Platform::Zhihu, s.article_platform_zhihu),
            ] {
                if ui
                    .add(egui::Button::new(label).selected(state.platform == platform))
                    .clicked()
                {
                    state.set_platform(platform);
                }
            }
        });

        ui.add_space(8.0);
        ui.label(s.article_image_mode);
        ui.horizontal(|ui| {
            for (mode, label) in [
                (ImageMode::KeepPath, s.article_image_keep),
                (ImageMode::InlineBase64, s.article_image_inline),
                (ImageMode::PrefixWith, s.article_image_prefix),
            ] {
                if ui
                    .add(egui::Button::new(label).selected(state.image_mode == mode))
                    .clicked()
                {
                    state.image_mode = mode;
                }
            }
        });
        if state.image_mode == ImageMode::PrefixWith {
            ui.add(
                egui::TextEdit::singleline(&mut state.image_prefix)
                    .hint_text(s.article_image_prefix_hint),
            );
        }

        ui.add_space(8.0);
        ui.label(s.article_math_mode);
        ui.horizontal(|ui| {
            for (mode, label) in [
                (MathMode::Png, s.article_math_png),
                (MathMode::Svg, s.article_math_svg),
            ] {
                if ui
                    .add(egui::Button::new(label).selected(state.math_mode == mode))
                    .clicked()
                {
                    state.math_mode = mode;
                }
            }
        });
        ui.checkbox(&mut state.keep_raw_html, s.article_keep_raw_html);

        ui.add_space(10.0);
        ui.label(RichText::new(s.article_notices).strong());
        let options = state.options(app.doc.dir(), app.prefs.render_math);
        let notices = app.cached_article_notices(&options);
        if notices.is_empty() {
            ui.label(RichText::new(s.article_notices_empty).small().weak());
        } else {
            for notice in &notices {
                ui.horizontal(|ui| {
                    ui.label("·");
                    ui.label(fill(
                        notice_text(notice.kind, s),
                        &[("n", &notice.count.to_string())],
                    ));
                });
            }
        }
        ui.label(RichText::new(s.article_preview_hint).small().weak());

        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.button(s.article_copy).clicked() {
                choice = ArticleChoice::Copy;
            }
            if ui.button(s.article_save).clicked() {
                choice = ArticleChoice::Save;
            }
            if ui.button(s.article_cancel).clicked() {
                choice = ArticleChoice::Cancel;
            }
        });
    });

    if choice != ArticleChoice::None {
        return choice;
    }
    if response.should_close() {
        return ArticleChoice::Cancel;
    }
    ArticleChoice::None
}

fn notice_text(kind: NoticeKind, s: &Strings) -> &'static str {
    match kind {
        NoticeKind::ExternalLink => s.notice_external_link,
        NoticeKind::LocalImage => s.notice_local_image,
        NoticeKind::DataUriImage => s.notice_data_uri_image,
        NoticeKind::Footnote => s.notice_footnote,
        NoticeKind::RawHtml => s.notice_raw_html,
        NoticeKind::Math => s.notice_math,
        NoticeKind::Mermaid => s.notice_mermaid,
        NoticeKind::MathFailed => s.notice_math_failed,
        NoticeKind::MermaidFailed => s.notice_mermaid_failed,
    }
}

/// 「插入表格」弹窗的操作结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableChoice {
    None,
    Cancel,
    Insert,
}

fn insert_table(app: &App, ctx: &Context, state: &mut InsertTableState) -> TableChoice {
    let s = app.prefs.language.strings();
    let mut choice = TableChoice::None;

    let response = Modal::new(egui::Id::unique("litesee.dialog.insert_table")).show(ctx, |ui| {
        ui.set_max_width(430.0);
        ui.heading(s.insert_table_title);
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            ui.label(s.insert_table_rows);
            ui.add(egui::DragValue::new(&mut state.rows).range(1..=crate::insert::MAX_DIM));
            ui.add_space(12.0);
            ui.label(s.insert_table_cols);
            ui.add(egui::DragValue::new(&mut state.cols).range(1..=crate::insert::MAX_DIM));
        });

        ui.horizontal(|ui| {
            ui.label(s.insert_table_align);
            for (align, label) in [
                (TableAlign::Left, s.insert_table_align_left),
                (TableAlign::Center, s.insert_table_align_center),
                (TableAlign::Right, s.insert_table_align_right),
            ] {
                if ui
                    .add(egui::Button::new(label).selected(state.align == align))
                    .clicked()
                {
                    state.align = align;
                }
            }
        });

        ui.add_space(10.0);
        let (markdown, _) = crate::insert::table(
            state.rows,
            state.cols,
            state.align,
            s.insert_table_header_prefix,
        );
        ui.label(RichText::new(markdown.trim_end()).monospace().small());

        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if ui.button(s.insert_table_insert).clicked() {
                choice = TableChoice::Insert;
            }
            if ui.button(s.insert_table_cancel).clicked() {
                choice = TableChoice::Cancel;
            }
        });
    });

    if choice != TableChoice::None {
        return choice;
    }
    if response.should_close() {
        return TableChoice::Cancel;
    }
    TableChoice::None
}

/// `Modal::show` 返回是否应该关闭（点背景、按 Esc、或点了关闭按钮）。
fn about(app: &mut App, ctx: &Context) -> bool {
    let s = app.prefs.language.strings();
    let response = Modal::new(egui::Id::unique("litesee.dialog.about")).show(ctx, |ui| {
        ui.set_max_width(470.0);
        ui.heading(s.app_name);
        ui.add_space(2.0);
        ui.label(
            RichText::new(fill(
                s.about_version,
                &[("version", env!("CARGO_PKG_VERSION"))],
            ))
            .small()
            .weak(),
        );
        ui.add_space(12.0);
        ui.label(s.about_tagline);

        ui.add_space(14.0);
        ui.label(RichText::new(s.about_stack_title).strong());
        for line in s.about_stack {
            ui.label(RichText::new(format!("· {line}")).small());
        }

        if let Some(path) = app.font_path {
            ui.add_space(12.0);
            ui.label(
                RichText::new(fill(s.font_note, &[("path", path)]))
                    .small()
                    .weak(),
            );
        }

        ui.add_space(14.0);
        ui.label(RichText::new(s.about_hint).small().weak());
    });

    response.should_close()
}

fn shortcuts(app: &App, ctx: &Context) -> bool {
    let s = app.prefs.language.strings();

    let response = Modal::new(egui::Id::unique("litesee.dialog.shortcuts")).show(ctx, |ui| {
        ui.set_max_width(430.0);
        ui.heading(s.shortcuts_title);
        ui.add_space(10.0);
        for (keys, description) in s.shortcuts {
            if description.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new(*keys).strong());
                continue;
            }
            // 占位符换成当前平台的标签：macOS 上是 ⌘，Windows / Linux 上是 Ctrl。
            let keys = fill_keys(ui.ctx(), keys);
            row(ui, &keys, description);
        }
    });

    response.should_close()
}

fn row(ui: &mut Ui, key: &str, description: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).monospace().small());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(description).small());
        });
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    None,
    Cancel,
    SaveAndProceed,
    Discard,
}

fn discard(app: &mut App, ctx: &Context, then: &AfterDiscard) -> Choice {
    let s = app.prefs.language.strings();
    let mut choice = Choice::None;

    let response = Modal::new(egui::Id::unique("litesee.dialog.discard")).show(ctx, |ui| {
        ui.set_max_width(430.0);
        ui.heading(s.discard_title);
        ui.add_space(8.0);
        ui.label(fill(s.discard_body, &[("name", &app.doc.display_name(s))]));
        ui.add_space(4.0);
        ui.label(RichText::new(describe(then, s)).small().weak());
        ui.add_space(16.0);

        ui.horizontal(|ui| {
            if ui.button(s.discard_save_continue).clicked() {
                choice = Choice::SaveAndProceed;
            }
            if ui.button(s.discard_discard).clicked() {
                choice = Choice::Discard;
            }
            if ui.button(s.discard_cancel).clicked() {
                choice = Choice::Cancel;
            }
        });
    });

    if choice != Choice::None {
        return choice;
    }
    if response.should_close() {
        return Choice::Cancel;
    }
    Choice::None
}

fn describe(then: &AfterDiscard, s: &Strings) -> &'static str {
    match then {
        AfterDiscard::NewFile => s.discard_new_file,
        AfterDiscard::OpenDialog => s.discard_open_dialog,
        AfterDiscard::OpenPath(_) => s.discard_open_path,
        AfterDiscard::Quit => s.discard_quit,
    }
}

/// 外部文件变动提示。返回 `None` 表示还没点任何按钮。
fn external_change(
    app: &App,
    ctx: &Context,
    conflict: DiskConflict,
    saving: bool,
) -> Option<ExternalChoice> {
    let s = app.prefs.language.strings();
    let mut choice = None;

    let response =
        Modal::new(egui::Id::unique("litesee.dialog.external_change")).show(ctx, |ui| {
            ui.set_max_width(430.0);
            ui.heading(s.external_title);
            ui.add_space(8.0);

            let body = match conflict {
                DiskConflict::Modified => s.external_body,
                DiskConflict::Missing => s.external_missing_body,
            };
            ui.label(fill(body, &[("name", &app.doc.display_name(s))]));
            if saving {
                ui.add_space(4.0);
                ui.label(RichText::new(s.external_save_warning).small().weak());
            } else if app.doc.dirty {
                ui.add_space(4.0);
                ui.label(RichText::new(s.external_dirty_warning).small().weak());
            }
            ui.add_space(16.0);

            ui.horizontal(|ui| {
                if conflict == DiskConflict::Missing {
                    // 文件已经没了，"重新加载"没有意义：让用户另存一份
                    if ui.button(s.dialog_save_as_title).clicked() {
                        choice = Some(ExternalChoice::SaveAs);
                    }
                } else if ui.button(s.external_reload).clicked() {
                    choice = Some(ExternalChoice::Reload);
                }
                if ui.button(s.external_overwrite).clicked() {
                    choice = Some(ExternalChoice::Overwrite);
                }
                if ui
                    .button(if saving {
                        s.discard_cancel
                    } else {
                        s.external_keep
                    })
                    .clicked()
                {
                    choice = Some(ExternalChoice::Keep);
                }
            });
        });

    if choice.is_some() {
        return choice;
    }
    if response.should_close() {
        return Some(ExternalChoice::Keep);
    }
    None
}
