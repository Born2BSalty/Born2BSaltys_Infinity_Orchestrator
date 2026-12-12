// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;

use crate::ui::install::stage_downloading::{check_prose_cell, sized_label};
use crate::ui::install::state_install::{ManualDownloadsState, ManualRowStatus};
use crate::ui::orchestrator::widgets::{BtnOpts, redesign_btn};
use crate::ui::shared::redesign_tokens::{
    ThemePalette, redesign_error, redesign_success, redesign_text_faint, redesign_text_muted,
    redesign_text_primary,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PanelAction {
    None,
    OpenPage(usize),
    PickFile(usize),
}

#[must_use]
pub(crate) fn render(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    state: &ManualDownloadsState,
    box_frame: egui::Frame,
    last_refusal: Option<&str>,
) -> PanelAction {
    let mut action = PanelAction::None;

    box_frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            egui::RichText::new("manual downloads")
                .size(11.0)
                .family(egui::FontFamily::Name("poppins_medium".into()))
                .color(redesign_text_muted(palette)),
        );
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(
                "Download these by hand and drop them into your Mods archive folder. BIO picks them up automatically.",
            )
            .size(13.0)
            .family(egui::FontFamily::Name("poppins_light".into()))
            .color(redesign_text_primary(palette)),
        );
        ui.add_space(10.0);

        action = render_grid(ui, palette, state);

        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(watching_line(&state.watched_folder))
                .size(13.0)
                .family(egui::FontFamily::Name("poppins_light".into()))
                .color(redesign_text_faint(palette)),
        );

        if !state.unmatched.is_empty() {
            ui.label(
                egui::RichText::new(format!(
                    "landed, matched nothing: {}",
                    capped_unmatched_list(&state.unmatched)
                ))
                .size(13.0)
                .family(egui::FontFamily::Name("poppins_light".into()))
                .color(redesign_text_faint(palette)),
            );
        }

        if let Some(reason) = last_refusal {
            ui.label(
                egui::RichText::new(reason)
                    .size(13.0)
                    .family(egui::FontFamily::Name("poppins_light".into()))
                    .color(redesign_error(palette)),
            );
        }
    });

    action
}

fn render_grid(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    state: &ManualDownloadsState,
) -> PanelAction {
    let mut action = PanelAction::None;
    let col_gap = 12.0;
    let from_w = 170.0;
    let status_w = 110.0;
    let actions_w = 200.0;
    let mod_w = f32::mul_add(
        col_gap,
        -3.0,
        ui.available_width() - from_w - status_w - actions_w,
    )
    .max(120.0);

    egui::ScrollArea::vertical()
        .max_height(120.0)
        .min_scrolled_height(120.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            egui::Grid::new("manual_downloads_grid")
                .num_columns(4)
                .spacing(egui::vec2(col_gap, 6.0))
                .min_col_width(0.0)
                .show(ui, |ui| {
                    grid_header(ui, palette, "mod", mod_w);
                    grid_header(ui, palette, "from", from_w);
                    grid_header(ui, palette, "status", status_w);
                    grid_header(ui, palette, "actions", actions_w);
                    ui.end_row();

                    for (index, row) in state.rows.iter().enumerate() {
                        sized_label(
                            ui,
                            mod_w,
                            &row.shown_label(),
                            14.0,
                            "poppins_medium",
                            redesign_text_primary(palette),
                        );
                        render_source_cell(ui, palette, from_w, &row.from);
                        render_status_cell(ui, palette, status_w, &row.status);

                        let disabled = matches!(
                            row.status,
                            ManualRowStatus::Found | ManualRowStatus::Skipped
                        );
                        let (open_clicked, pick_clicked) =
                            render_actions_cell(ui, palette, actions_w, &row.page_url, disabled);
                        if open_clicked {
                            action = PanelAction::OpenPage(index);
                        } else if pick_clicked {
                            action = PanelAction::PickFile(index);
                        }
                        ui.end_row();
                    }
                });
        });

    action
}

fn render_source_cell(ui: &mut egui::Ui, palette: ThemePalette, w: f32, source: &str) {
    let (host, reason) = source
        .split_once('\n')
        .filter(|(host, _)| !host.contains(' '))
        .unwrap_or(("", source));
    let sign_in_pending = reason == "source check failed: GitLab authorization is pending";
    let label = match (sign_in_pending, host) {
        (true, "") => "Sign-in pending".to_string(),
        (true, host) => format!("{host}\nSign-in pending"),
        (false, _) => source.to_string(),
    };
    let mut layout = egui::text::LayoutJob::simple(
        label,
        egui::FontId::new(13.0, egui::FontFamily::Name("poppins_light".into())),
        redesign_text_faint(palette),
        w,
    );
    if !sign_in_pending {
        layout.wrap.max_rows = 3;
    }
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(layout));
    let needs_hover_text = !galley.elided;
    let response = ui.add_sized(egui::vec2(w, 18.0), egui::Label::new(galley));
    if needs_hover_text {
        response.on_hover_text(source);
    }
}

fn watching_line(watched_folder: &str) -> String {
    if watched_folder.is_empty() {
        "set your Mods archive folder in Settings \u{2192} Paths and BIO will watch it for these files".to_string()
    } else {
        format!("watching {watched_folder}")
    }
}

fn capped_unmatched_list(unmatched: &[String]) -> String {
    const CAP: usize = 3;
    if unmatched.len() <= CAP {
        return unmatched.join(", ");
    }
    let shown = unmatched[..CAP].join(", ");
    let more = unmatched.len() - CAP;
    format!("{shown} and {more} more")
}

fn grid_header(ui: &mut egui::Ui, palette: ThemePalette, text: &str, w: f32) {
    sized_label(
        ui,
        w,
        text,
        14.0,
        "poppins_light",
        redesign_text_muted(palette),
    );
}

fn render_status_cell(ui: &mut egui::Ui, palette: ThemePalette, w: f32, status: &ManualRowStatus) {
    match status {
        ManualRowStatus::Waiting => {
            sized_label(
                ui,
                w,
                "waiting",
                14.0,
                "poppins_medium",
                redesign_text_faint(palette),
            );
        }
        ManualRowStatus::Found => {
            check_prose_cell(ui, w, "found", redesign_success(palette));
        }
        ManualRowStatus::Refused(_) => {
            sized_label(
                ui,
                w,
                "refused",
                14.0,
                "poppins_medium",
                redesign_error(palette),
            );
        }
        ManualRowStatus::Skipped => {
            sized_label(
                ui,
                w,
                "skipped",
                14.0,
                "poppins_medium",
                redesign_text_faint(palette),
            );
        }
    }
}

fn render_actions_cell(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    w: f32,
    page_url: &str,
    disabled: bool,
) -> (bool, bool) {
    let mut open_clicked = false;
    let mut pick_clicked = false;
    ui.allocate_ui_with_layout(
        egui::vec2(w, 18.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            if !page_url.is_empty() {
                let opts = BtnOpts {
                    small: true,
                    disabled,
                    ..Default::default()
                };
                if redesign_btn(ui, palette, "Open page", opts).clicked() {
                    open_clicked = true;
                }
                ui.add_space(8.0);
            }
            let opts = BtnOpts {
                small: true,
                disabled,
                ..Default::default()
            };
            if redesign_btn(ui, palette, "Pick file…", opts).clicked() {
                pick_clicked = true;
            }
        },
    );
    (open_clicked, pick_clicked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::install::state_install::ManualDownloadRow;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn source_check_error_panel_renders_saved_message() {
        let pending = "gitlab.com\nsource check failed: GitLab authorization is pending";
        for (palette, theme) in [(ThemePalette::Dark, "dark"), (ThemePalette::Light, "light")] {
            for (source, label) in [
                (pending, "gitlab.com\nSign-in pending"),
                (
                    "gitlab.com\nsource check failed: HTTP 403: access denied while checking the pinned commit for this repository",
                    "gitlab.com\nsource check failed: HTTP 403: access denied while checking the pinned commit for this repository",
                ),
                (
                    "source check failed: HTTP 403: access denied",
                    "source check failed: HTTP 403: access denied",
                ),
                ("example.org", "example.org"),
            ] {
                let state = ManualDownloadsState {
                    rows: vec![ManualDownloadRow {
                        label: "Example mod".to_string(),
                        tp_file: String::new(),
                        from: source.to_string(),
                        page_url: "https://example.org/mod".to_string(),
                        status: ManualRowStatus::Waiting,
                    }],
                    ..ManualDownloadsState::default()
                };
                let mut harness = Harness::builder()
                    .with_size(egui::vec2(1100.0, 360.0))
                    .with_max_steps(12)
                    .build_ui_state(
                        move |root_ui, fonts_ready| {
                            let ctx = &root_ui.ctx().clone();
                            if !*fonts_ready {
                                crate::ui::shared::redesign_fonts::install_redesign_fonts(ctx);
                                *fonts_ready = true;
                                ctx.request_repaint();
                                return;
                            }
                            ctx.set_visuals(crate::ui::shared::redesign_visuals::build_for(
                                palette,
                            ));
                            root_ui.set_style(ctx.global_style());
                            egui::CentralPanel::default().show(root_ui, |ui| {
                                let _ = render(ui, palette, &state, egui::Frame::NONE, None);
                            });
                        },
                        false,
                    );
                harness.run_steps(3);
                for expected in ["waiting", "Open page", "Pick file…", label] {
                    let check_bounds = source == pending && expected == label;
                    let painted = harness.output().shapes.iter().any(|clipped| {
                        matches!(&clipped.shape, egui::Shape::Text(text)
                        if text.galley.text() == expected
                            && (!check_bounds || !text.galley.elided
                                && clipped.clip_rect.contains_rect(text.visual_bounding_rect())))
                    });
                    assert!(painted, "missing or clipped text {expected:?}");
                }
                let before_hover = harness.query_all_by_label(source).count();
                harness.get_by_label(label).hover();
                harness.run_steps(4);
                assert_eq!(harness.query_all_by_label(source).count(), before_hover + 1);
                if source == pending
                    && let Some(output) = std::env::var_os("BIO_TEST_SCREENSHOT_DIR")
                {
                    let output = std::path::PathBuf::from(output);
                    std::fs::create_dir_all(&output).unwrap();
                    harness
                        .render()
                        .unwrap()
                        .save(output.join(format!("source-check-error-{theme}.png")))
                        .unwrap();
                }
            }
        }
    }

    #[test]
    fn watching_line_copy_with_and_without_folder() {
        assert_eq!(
            watching_line("D:\\BIO\\archives"),
            "watching D:\\BIO\\archives"
        );
        assert_eq!(
            watching_line(""),
            "set your Mods archive folder in Settings \u{2192} Paths and BIO will watch it for these files"
        );
    }

    #[test]
    fn capped_unmatched_list_shows_three_then_a_count() {
        let names: Vec<String> = ["a.zip", "b.zip", "c.zip"]
            .into_iter()
            .map(str::to_string)
            .collect();
        assert_eq!(capped_unmatched_list(&names), "a.zip, b.zip, c.zip");

        let seven: Vec<String> = [
            "a.zip", "b.zip", "c.zip", "d.zip", "e.zip", "f.zip", "g.zip",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        assert_eq!(
            capped_unmatched_list(&seven),
            "a.zip, b.zip, c.zip and 4 more"
        );
    }
}
