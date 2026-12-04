//! 中文字体加载。
//!
//! egui 自带字体只有拉丁字形，中文会渲染成空白方块，所以必须挂一个系统中文字体
//! 做 fallback。epaint 在字库解析失败时是直接 `panic!` 的（见 epaint/src/text/fonts.rs），
//! 因此这里先用 skrifa（epaint 内部用的同一个解析器）**试解析**，确认可用才交给 egui。

use std::sync::Arc;

/// 候选字体路径，按优先级排列。跨平台的常见位置都列上，第一个能解析的胜出。
const CANDIDATES: &[&str] = &[
    // macOS
    "/System/Library/Fonts/PingFang.ttc",
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    "/System/Library/Fonts/STHeiti Medium.ttc",
    "/System/Library/Fonts/STHeiti Light.ttc",
    "/System/Library/Fonts/Supplemental/Songti.ttc",
    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    // Linux
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    "/usr/share/fonts/truetype/arphic/uming.ttc",
    // Windows
    "C:/Windows/Fonts/msyh.ttc",
    "C:/Windows/Fonts/simhei.ttf",
    "C:/Windows/Fonts/simsun.ttc",
];

/// 装好字体后返回实际用到的字体路径，方便日志里说明情况。
pub fn install(ctx: &egui::Context) -> Option<&'static str> {
    let mut defs = egui::FontDefinitions::default();

    let Some(found) = find_usable_cjk_font() else {
        ctx.set_fonts(defs);
        return None;
    };

    const NAME: &str = "cjk_fallback";
    // epaint 0.38 起，同一行里的字形（包括 fallback 字体）都落在主字体的基线上，
    // 不再需要手动用 FontTweak 平移中文字形；这里只负责把字体挂上去。
    defs.font_data.insert(
        NAME.to_owned(),
        Arc::new(egui::FontData {
            font: Arc::new(found.bytes),
            index: found.face_index,
            tweak: egui::FontTweak::default(),
        }),
    );
    // 追加为兜底：拉丁字形仍然走 egui 自带字体，中文缺字时落到这里。
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        defs.families
            .entry(family)
            .or_default()
            .push(NAME.to_owned());
    }

    ctx.set_fonts(defs);
    Some(found.path)
}

struct FoundFont {
    path: &'static str,
    face_index: u32,
    bytes: Vec<u8>,
}

fn find_usable_cjk_font() -> Option<FoundFont> {
    for path in CANDIDATES {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };

        // .ttc 是字体集合，一个文件里有多套字形，逐个面探测。
        let faces = if bytes.starts_with(b"ttcf") { 8 } else { 1 };
        for face_index in 0..faces {
            if skrifa::FontRef::from_index(&bytes, face_index).is_ok() {
                return Some(FoundFont {
                    path,
                    face_index,
                    bytes,
                });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一行里拉丁字符和中文的基线。epaint 0.38 起，fallback 字形的 `pos.y`
    /// 直接取主字体的基线，不再需要按 FontTweak 补算平移。
    fn visual_baselines(
        ctx: &egui::Context,
        family: egui::FontFamily,
        size: f32,
    ) -> Option<(f32, f32)> {
        let galley = ctx.fonts_mut(|fonts| {
            fonts.layout_no_wrap(
                "a中".to_owned(),
                egui::FontId::new(size, family),
                egui::Color32::BLACK,
            )
        });
        let row = galley.rows.first()?;
        let latin = row.row.glyphs.iter().find(|g| g.chr == 'a')?.pos.y;
        let cjk = row.row.glyphs.iter().find(|g| g.chr == '中')?.pos.y;
        Some((latin, cjk))
    }

    #[test]
    fn mixed_cjk_and_latin_share_a_baseline() {
        // 机器上没装中文字体的话，这条断言无从谈起
        if find_usable_cjk_font().is_none() {
            return;
        }

        let ctx = egui::Context::default();
        install(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();

        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            for size in [12.0, 16.0, 24.0] {
                let (latin, cjk) = visual_baselines(&ctx, family.clone(), size).unwrap();
                let diff = (cjk - latin).abs();
                // 两者的 pos.y 都由主字体基线决定；留点余量给取整误差
                assert!(
                    diff <= 1.0,
                    "{family:?} @ {size}px: 中文基线与拉丁基线差了 {diff}px"
                );
            }
        }
    }
}
