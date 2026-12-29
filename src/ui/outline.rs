//! 左侧大纲：列出文档里所有 ATX 标题，点一下就跳到对应行。

use egui::{Align, Layout, RichText, ScrollArea, Sense, Ui};

use crate::app::{Action, App, Reveal};
use crate::i18n::fill;
use crate::shortcuts;

/// 标题在侧栏里最多显示这么多字符，超出打省略号（完整文本放在悬停提示里）。
const MAX_TITLE_CHARS: usize = 34;

pub fn show(app: &mut App, ui: &mut Ui, _actions: &mut Vec<Action>) {
    let App {
        headings,
        prefs,
        reveal,
        cursor_line,
        line_index,
        ..
    } = app;
    let s = prefs.language.strings();
    // 提示里的 {toggle_outline} 换成当前平台的按键标签
    let hide_hint = shortcuts::fill_keys(ui.ctx(), s.outline_hide_hint);

    egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(s.outline_title).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("✕").on_hover_text(&hide_hint).clicked() {
                        prefs.show_outline = false;
                    }
                    if !headings.is_empty() {
                        ui.label(RichText::new(headings.len().to_string()).small().weak());
                    }
                });
            });

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);

            ScrollArea::vertical()
                .id_salt("litesee.outline.scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if headings.is_empty() {
                        ui.add_space(20.0);
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new(s.outline_empty).weak());
                            ui.add_space(2.0);
                            ui.label(RichText::new(s.outline_empty_hint).weak().small());
                        });
                        return;
                    }

                    let visuals = ui.visuals().clone();
                    for heading in headings.iter() {
                        let indent = (heading.level.saturating_sub(1) as f32) * 12.0;
                        let active = *cursor_line == heading.line;

                        let label = if heading.text.is_empty() {
                            s.outline_untitled.to_owned()
                        } else {
                            clip(&heading.text, MAX_TITLE_CHARS)
                        };

                        let mut text = RichText::new(label)
                            .size(if heading.level <= 2 { 14.0 } else { 12.5 })
                            .color(if active {
                                visuals.strong_text_color()
                            } else {
                                visuals.text_color()
                            });
                        if heading.level <= 2 {
                            text = text.strong();
                        }
                        if active {
                            text = text.underline();
                        }

                        ui.horizontal(|ui| {
                            ui.add_space(indent);
                            ui.label(
                                RichText::new(format!("H{}", heading.level))
                                    .size(10.0)
                                    .weak(),
                            );
                            // 按当前栏宽截断，而不是无限占宽：否则长标题会把可拖动的侧栏撑宽，
                            // 并且这个宽度还会被 egui 的 PanelState 记下来，看起来像有最小宽度。
                            let response = ui.add(
                                egui::Label::new(text)
                                    .truncate()
                                    .show_tooltip_when_elided(false)
                                    .sense(Sense::click()),
                            );
                            if response.clicked() {
                                let at = line_index.line_char_offset(heading.line);
                                *reveal = Some(Reveal {
                                    char_start: at,
                                    char_end: at,
                                });
                            }
                            response.on_hover_text(fill(
                                s.outline_tooltip,
                                &[
                                    ("line", &(heading.line + 1).to_string()),
                                    ("text", &heading.text),
                                ],
                            ));
                        });
                    }
                });
        });
}

fn clip(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push('…');
    out
}
