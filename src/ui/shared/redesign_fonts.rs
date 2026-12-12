// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;

const POPPINS_LIGHT: &[u8] = include_bytes!("../../../assets/fonts/Poppins-Light.ttf");
const POPPINS_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/Poppins-Medium.ttf");
const POPPINS_BOLD: &[u8] = include_bytes!("../../../assets/fonts/Poppins-Bold.ttf");
const FIRACODE_NERD_LIGHT: &[u8] =
    include_bytes!("../../../assets/fonts/FiraCodeNerdFont-Light.ttf");

pub fn install_redesign_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    register_font(&mut fonts, "poppins_light", POPPINS_LIGHT);
    register_font(&mut fonts, "poppins_medium", POPPINS_MEDIUM);
    register_font(&mut fonts, "poppins_bold", POPPINS_BOLD);
    register_font(&mut fonts, "firacode_nerd", FIRACODE_NERD_LIGHT);

    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, "poppins_medium".to_owned());

    fonts
        .families
        .entry(egui::FontFamily::Monospace)
        .or_default()
        .insert(0, "firacode_nerd".to_owned());

    for poppins in ["poppins_light", "poppins_medium", "poppins_bold"] {
        fonts.families.insert(
            egui::FontFamily::Name(poppins.into()),
            vec![poppins.to_owned(), "firacode_nerd".to_owned()],
        );
    }
    fonts.families.insert(
        egui::FontFamily::Name("firacode_nerd".into()),
        vec!["firacode_nerd".to_owned()],
    );

    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing.y = 3.0;
        style.spacing.button_padding = egui::vec2(4.0, 1.0);
        style.spacing.interact_size.y = 18.0;
        for (text_style, size) in [
            (egui::TextStyle::Body, 12.5),
            (egui::TextStyle::Button, 12.5),
            (egui::TextStyle::Monospace, 12.0),
        ] {
            if let Some(font) = style.text_styles.get_mut(&text_style) {
                font.size = size;
            }
        }
    });
}

fn register_font(fonts: &mut egui::FontDefinitions, name: &'static str, bytes: &'static [u8]) {
    if bytes.is_empty() {
        return;
    }
    fonts
        .font_data
        .insert(name.to_owned(), egui::FontData::from_static(bytes).into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poppins_families_fall_back_for_the_arrow_glyph() {
        let ctx = egui::Context::default();
        install_redesign_fonts(&ctx);
        ctx.run_pass(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();

        ctx.fonts_mut(|f| {
            for poppins in ["poppins_light", "poppins_medium", "poppins_bold"] {
                assert!(
                    f.has_glyph(
                        &egui::FontId::new(13.0, egui::FontFamily::Name(poppins.into())),
                        '\u{2192}'
                    ),
                    "{poppins} must draw the arrow used in \"Settings \u{2192} Paths\""
                );
            }
        });
    }

    #[test]
    fn redesign_fonts_register() {
        let ctx = egui::Context::default();
        install_redesign_fonts(&ctx);
        ctx.run_pass(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();

        ctx.fonts_mut(|f| {
            let _light = f.glyph_width(
                &egui::FontId::new(12.0, egui::FontFamily::Name("poppins_light".into())),
                'A',
            );
            let _medium = f.glyph_width(
                &egui::FontId::new(12.0, egui::FontFamily::Name("poppins_medium".into())),
                'A',
            );
            let _bold = f.glyph_width(
                &egui::FontId::new(12.0, egui::FontFamily::Name("poppins_bold".into())),
                'A',
            );
            let _mono = f.glyph_width(
                &egui::FontId::new(12.0, egui::FontFamily::Name("firacode_nerd".into())),
                'A',
            );
        });
    }
}
