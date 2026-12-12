// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;

use crate::app::app_step2_router::NEW_MOD_CARD_KEY;
use crate::app::mod_downloads;
use crate::app::state::{
    Step2State, VersionsChip, VersionsDrawerUi, VersionsMenu, VersionsSheet, WizardState,
    exact_log_ready_to_install, update_pipeline_busy,
};
use crate::app::step2_action::Step2Action;
use crate::app::versions_view::{self, FetchOffer, VersionCard, VersionsView};
use crate::ui::orchestrator::orchestrator_app::OrchestratorApp;
use crate::ui::orchestrator::widgets::drawer::{self, DrawerSpec, DrawerWidth};
use crate::ui::orchestrator::widgets::{
    BtnOpts, InputOpts, clipboard, redesign_btn, redesign_text_input,
};
use crate::ui::shared::redesign_tokens::{
    REDESIGN_TITLEBAR_HEIGHT_PX, ThemePalette, redesign_accent, redesign_accent_hover,
    redesign_border_strong, redesign_input_bg, redesign_pill_text, redesign_shell_bg,
    redesign_text_faint, redesign_text_muted, redesign_text_primary,
};
use crate::ui::step2::update_check_popup_report_step2::build_popup_report;
use crate::ui::workspace::step2_log_glue::forget_imported_logs;

use super::{versions_card, versions_form, versions_icons, versions_menus, versions_sheets};

type FileStamp = (u64, u128);
type TiersCacheKey = (Option<PathBuf>, FileStamp, FileStamp);

#[derive(Clone)]
struct TiersCache {
    key: TiersCacheKey,
    tiers: Arc<mod_downloads::SourceTiers>,
}

fn file_stamp(path: &std::path::Path) -> FileStamp {
    let Ok(meta) = std::fs::metadata(path) else {
        return (0, 0);
    };
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    (meta.len(), modified)
}

fn cached_source_tiers(ctx: &egui::Context) -> Arc<mod_downloads::SourceTiers> {
    let modlist_path = mod_downloads::active_modlist_downloads_path();
    let modlist_stamp = modlist_path.as_deref().map_or((0, 0), file_stamp);
    let user_stamp = file_stamp(&mod_downloads::mod_downloads_user_path());
    let key: TiersCacheKey = (modlist_path.clone(), modlist_stamp, user_stamp);
    let id = egui::Id::unique("versions_drawer_source_tiers_cache");
    if let Some(cache) = ctx.data(|d| d.get_temp::<TiersCache>(id))
        && cache.key == key
    {
        return cache.tiers;
    }
    let modlist_text = modlist_path.map_or_else(Default::default, |path| {
        std::fs::read_to_string(path).unwrap_or_default()
    });
    let tiers = Arc::new(mod_downloads::load_source_tiers(&modlist_text));
    ctx.data_mut(|d| {
        d.insert_temp(
            id,
            TiersCache {
                key,
                tiers: tiers.clone(),
            },
        );
    });
    tiers
}

struct HeaderCtx {
    report_text: String,
    busy: bool,
    fetching: bool,
    suppress_escape: bool,
    check_sources_label: &'static str,
    retry_count: usize,
}

fn build_header_ctx(orchestrator: &OrchestratorApp) -> HeaderCtx {
    let exact_log = orchestrator
        .wizard_state
        .step1
        .installs_exactly_from_weidu_logs();
    let good_to_go = exact_log_ready_to_install(&orchestrator.wizard_state);
    let report_text = build_popup_report(&orchestrator.wizard_state, exact_log, good_to_go);
    let busy = update_pipeline_busy(&orchestrator.wizard_state.step2);
    let fetching = orchestrator
        .wizard_state
        .step2
        .update_selected_download_running
        || orchestrator
            .wizard_state
            .step2
            .update_selected_extract_running;
    let suppress_escape = orchestrator.wizard_state.step2.versions_ui.menu.is_some()
        || orchestrator.wizard_state.step2.versions_ui.sheet.is_some();
    let retry_count = orchestrator
        .wizard_state
        .step2
        .update_selected_exact_version_retry_requests
        .len();
    HeaderCtx {
        report_text,
        busy,
        fetching,
        suppress_escape,
        check_sources_label: header_button_label(&orchestrator.wizard_state.step2),
        retry_count,
    }
}

const fn header_button_label(step2: &Step2State) -> &'static str {
    if step2.is_scanning {
        "Scanning\u{2026}"
    } else if step2.update_selected_check_running {
        "Checking\u{2026}"
    } else if step2.update_selected_download_running || step2.update_selected_extract_running {
        "Fetching\u{2026}"
    } else {
        "Check sources"
    }
}

fn active_modlist_id(orchestrator: &OrchestratorApp) -> Option<String> {
    let id = orchestrator.workspace_view.modlist_id.trim();
    (!id.is_empty()).then(|| id.to_string())
}

fn active_modlist_display_name(orchestrator: &OrchestratorApp) -> String {
    let Some(id) = active_modlist_id(orchestrator) else {
        return orchestrator.workspace_view.modlist_name.clone();
    };
    orchestrator
        .registry
        .entries
        .iter()
        .find(|entry| entry.id == id)
        .map_or_else(
            || orchestrator.workspace_view.modlist_name.clone(),
            |entry| entry.name.clone(),
        )
}

fn ensure_known_extras(orchestrator: &mut OrchestratorApp) {
    if orchestrator.wizard_state.step2.versions_ui.known.is_some() {
        return;
    }
    let active_id = active_modlist_id(orchestrator);
    let lists: Vec<(String, String)> = orchestrator
        .registry
        .entries
        .iter()
        .map(|entry| (entry.id.clone(), entry.name.clone()))
        .collect();
    let extras = versions_view::load_known_extras(active_id.as_deref(), &lists);
    orchestrator.wizard_state.step2.versions_ui.known = Some(extras);
}

fn note_who(orchestrator: &OrchestratorApp) -> String {
    if mod_downloads::active_modlist_downloads_path().is_some() {
        let name = orchestrator.workspace_view.modlist_name.trim();
        if name.is_empty() {
            "My default".to_string()
        } else {
            name.to_string()
        }
    } else {
        "My default".to_string()
    }
}

struct RenderPrep {
    tiers: Arc<mod_downloads::SourceTiers>,
    view: Arc<VersionsView>,
    subtitle: String,
    header: HeaderCtx,
}

fn scan_stable_view(
    orchestrator: &mut OrchestratorApp,
    tiers: &mod_downloads::SourceTiers,
) -> Arc<VersionsView> {
    let state = &orchestrator.wizard_state;
    if state.step2.is_scanning
        && let Some(cached) = state.step2.versions_ui.scan_view_cache.as_deref()
    {
        let mut view = cached.clone();
        versions_view::refresh_fetch_phase(&mut view, state);
        return Arc::new(view);
    }
    let view = Arc::new(versions_view::build_versions_view(
        state,
        tiers,
        state.step2.versions_ui.known.as_ref(),
    ));
    if !state.step2.is_scanning {
        orchestrator.wizard_state.step2.versions_ui.scan_view_cache = Some(Arc::clone(&view));
    }
    view
}

fn clear_idle_fetching_tp2(step2: &mut Step2State) {
    if !update_pipeline_busy(step2) {
        step2.versions_ui.fetching_tp2 = None;
    }
}

fn next_queued_fetch(versions_ui: &mut VersionsDrawerUi, view: &VersionsView) -> Option<String> {
    while let Some(tp2) = versions_ui.pop_queued() {
        if view
            .cards
            .iter()
            .any(|card| card.tp2 == tp2 && card.offer != FetchOffer::None && !card.locked)
        {
            return Some(tp2);
        }
    }
    None
}

fn maybe_emit_queued_fetch(
    orchestrator: &mut OrchestratorApp,
    view: &VersionsView,
    action: &mut Option<Step2Action>,
) {
    let step2 = &mut orchestrator.wizard_state.step2;
    if action.is_some() || update_pipeline_busy(step2) {
        return;
    }
    if let Some(tp2) = next_queued_fetch(&mut step2.versions_ui, view) {
        step2.versions_ui.fetching_tp2 = Some(tp2.clone());
        *action = Some(Step2Action::DownloadUpdateFor { tp2 });
    }
}

fn prepare_render(
    ctx: &egui::Context,
    orchestrator: &mut OrchestratorApp,
    action: &mut Option<Step2Action>,
) -> RenderPrep {
    if let Some(toast) = orchestrator
        .wizard_state
        .step2
        .versions_ui
        .pending_toast
        .take()
    {
        orchestrator.notification_manager.success(toast);
    }

    ensure_known_extras(orchestrator);
    clear_idle_fetching_tp2(&mut orchestrator.wizard_state.step2);
    settle_versions_scope(&mut orchestrator.wizard_state.step2);
    hold_missing_keys(&mut orchestrator.wizard_state.step2);
    let tiers = cached_source_tiers(ctx);
    let view = scan_stable_view(orchestrator, &tiers);

    maybe_emit_auto_check(orchestrator, action);

    let modlist_name = orchestrator.workspace_view.modlist_name.clone();
    let subtitle = subtitle_text(orchestrator, &modlist_name, view.cards.len());
    let header = build_header_ctx(orchestrator);
    RenderPrep {
        tiers,
        view,
        subtitle,
        header,
    }
}

const VERSIONS_TITLE: &str = "Versions";
const MISSING_FROM_LOGS_PILL: &str = "Missing from logs";

fn settle_versions_scope(step2: &mut Step2State) {
    if update_pipeline_busy(step2) {
        return;
    }
    if step2.versions_ui.log_pending_scope && step2.logged_missing_count() == 0 {
        set_versions_scope(step2, false);
    }
}

const fn set_versions_scope(step2: &mut Step2State, missing_only: bool) {
    step2.versions_ui.log_pending_scope = missing_only;
}

fn hold_missing_keys(step2: &mut Step2State) {
    if !update_pipeline_busy(step2) || step2.versions_ui.shown_missing_keys.is_empty() {
        step2.versions_ui.shown_missing_keys = step2.logged_missing_keys();
    }
}

fn missing_filter(versions_ui: &VersionsDrawerUi) -> Option<&BTreeSet<String>> {
    versions_ui
        .log_pending_scope
        .then_some(&versions_ui.shown_missing_keys)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChipPick {
    Missing,
    Filter(VersionsChip),
}

fn chip_active(versions_ui: &VersionsDrawerUi, pick: ChipPick) -> bool {
    match pick {
        ChipPick::Missing => versions_ui.log_pending_scope,
        ChipPick::Filter(chip) => !versions_ui.log_pending_scope && versions_ui.chip == chip,
    }
}

const fn pick_chip(step2: &mut Step2State, pick: ChipPick) {
    match pick {
        ChipPick::Missing => set_versions_scope(step2, true),
        ChipPick::Filter(chip) => {
            set_versions_scope(step2, false);
            step2.versions_ui.chip = chip;
        }
    }
}

const fn chip_matches(card: &VersionCard, chip: VersionsChip) -> bool {
    match chip {
        VersionsChip::All => true,
        VersionsChip::Fetch => matches!(card.status, versions_view::CardStatus::Fetch),
        VersionsChip::Attention => matches!(card.status, versions_view::CardStatus::Attention),
        VersionsChip::Locked => card.locked,
    }
}

fn card_passes(
    card: &VersionCard,
    search: &str,
    chip: VersionsChip,
    missing: Option<&BTreeSet<String>>,
    title: impl FnOnce() -> String,
) -> bool {
    let matches_search = search.is_empty()
        || card.name.to_ascii_lowercase().contains(search)
        || title().to_ascii_lowercase().contains(search);
    let matches_filter =
        missing.map_or_else(|| chip_matches(card, chip), |keys| keys.contains(&card.tp2));
    matches_search && matches_filter
}

fn footer_fetch_count(view: &VersionsView, missing: Option<&BTreeSet<String>>) -> usize {
    missing.map_or(view.fetch_count, |keys| {
        view.cards
            .iter()
            .filter(|card| {
                matches!(card.status, versions_view::CardStatus::Fetch) && keys.contains(&card.tp2)
            })
            .count()
    })
}

pub(crate) fn render(
    ctx: &egui::Context,
    orchestrator: &mut OrchestratorApp,
    action: &mut Option<Step2Action>,
    palette: ThemePalette,
) {
    if !orchestrator.wizard_state.step2.update_selected_popup_open {
        return;
    }

    let RenderPrep {
        tiers,
        view,
        subtitle,
        header,
    } = prepare_render(ctx, orchestrator, action);
    let busy = header.busy;
    let flags = footer_flags(&orchestrator.wizard_state.step2);
    let fetch_count = footer_fetch_count(
        &view,
        missing_filter(&orchestrator.wizard_state.step2.versions_ui),
    );

    let spec = DrawerSpec {
        id_salt: "versions_drawer",
        title: VERSIONS_TITLE,
        subtitle: &subtitle,
        width: DrawerWidth::Wide,
        header_button: Some(drawer::HeaderButton {
            label: header.check_sources_label,
            enabled: !busy,
            primary: true,
        }),
        suppress_escape: header.suppress_escape,
    };

    let mut body_action: Option<Step2Action> = None;
    let mut anchor_for_menu: Option<AnchorInfo> = None;
    let mut footer = FooterOutcome::default();
    let list_env = CardListEnv {
        view: &view,
        tiers: &tiers,
        busy,
    };

    let response = drawer::render(
        ctx,
        palette,
        &spec,
        |ui| {
            if view.log_missing_count > 0 {
                render_log_strip(ui, orchestrator, palette, view.log_missing_count);
            }
            if header.retry_count > 0 {
                render_exact_version_miss_strip(
                    ui,
                    orchestrator,
                    palette,
                    busy,
                    header.retry_count,
                    &mut body_action,
                );
            }
            render_filter_row(ui, orchestrator, palette, &view);
            render_card_list(
                ui,
                orchestrator,
                palette,
                &list_env,
                &mut body_action,
                &mut anchor_for_menu,
            );
        },
        |ui| {
            let mut footer_ctx = FooterCtx {
                fetch_count,
                busy,
                fetching: header.fetching,
                flags,
                report_text: &header.report_text,
                outcome: &mut footer,
            };
            render_footer(ui, palette, &mut footer_ctx);
        },
    );

    if response.header_clicked && !busy && body_action.is_none() {
        body_action = Some(handle_header_click(orchestrator, &view));
    }

    if let Some(a) = body_action.or(footer.action) {
        *action = Some(a);
    }

    if response.close_requested || footer.close {
        close_drawer(orchestrator);
        return;
    }

    if footer.add_source {
        open_new_mod_sheet(ctx, orchestrator);
    }
    finish_render(
        ctx,
        orchestrator,
        palette,
        &list_env,
        action,
        anchor_for_menu,
    );
    maybe_emit_queued_fetch(orchestrator, &view, action);
}

fn handle_header_click(orchestrator: &mut OrchestratorApp, view: &VersionsView) -> Step2Action {
    let repos: Vec<String> = view
        .cards
        .iter()
        .filter_map(|card| card.repo.clone())
        .collect();
    crate::app::github_release_list::drop_cached_release_lists(&repos);
    orchestrator.wizard_state.step2.versions_ui.release_list =
        crate::app::github_release_list::ReleaseListState::default();
    Step2Action::PreviewUpdateSelected
}

fn close_drawer(orchestrator: &mut OrchestratorApp) {
    close_versions_drawer(&mut orchestrator.wizard_state.step2);
}

pub(crate) fn close_versions_drawer(step2: &mut Step2State) {
    step2.update_selected_popup_open = false;
    step2.versions_ui = VersionsDrawerUi::default();
    step2.update_selected_confirm_latest_fallback_open = false;
    versions_sheets::clear_editor_state(step2);
}

struct CardListEnv<'a> {
    view: &'a VersionsView,
    tiers: &'a mod_downloads::SourceTiers,
    busy: bool,
}

fn finish_render(
    ctx: &egui::Context,
    orchestrator: &mut OrchestratorApp,
    palette: ThemePalette,
    env: &CardListEnv<'_>,
    action: &mut Option<Step2Action>,
    anchor_for_menu: Option<AnchorInfo>,
) {
    let drawer_rect = drawer_rect(ctx);
    let menu_open_before = orchestrator.wizard_state.step2.versions_ui.menu.is_some();
    render_open_menu(ctx, orchestrator, palette, env, action, anchor_for_menu);
    let escape_active_for_sheet =
        !menu_open_before && orchestrator.wizard_state.step2.versions_ui.menu.is_none();
    render_open_sheet(
        ctx,
        orchestrator,
        palette,
        drawer_rect,
        env.busy,
        escape_active_for_sheet,
        action,
    );
}

struct AnchorInfo {
    rect: egui::Rect,
    response: egui::Response,
}

fn render_exact_version_miss_strip(
    ui: &mut egui::Ui,
    orchestrator: &mut OrchestratorApp,
    palette: ThemePalette,
    busy: bool,
    n: usize,
    body_action: &mut Option<Step2Action>,
) {
    let confirm_open = orchestrator
        .wizard_state
        .step2
        .update_selected_confirm_latest_fallback_open;
    ui.horizontal(|ui| {
        if confirm_open {
            render_latest_fallback_confirm_inline(ui, orchestrator, palette, busy, body_action);
        } else {
            render_latest_fallback_prompt(ui, orchestrator, palette, busy, n);
        }
    });
    ui.add_space(8.0);
}

fn render_latest_fallback_prompt(
    ui: &mut egui::Ui,
    orchestrator: &mut OrchestratorApp,
    palette: ThemePalette,
    busy: bool,
    n: usize,
) {
    let word = if n == 1 { "mod" } else { "mods" };
    let verb = if n == 1 { "has" } else { "have" };
    ui.label(
        egui::RichText::new(format!(
            "{n} {word} {verb} no release matching the WeiDU log version"
        ))
        .size(12.0)
        .family(egui::FontFamily::Name("poppins_light".into()))
        .color(redesign_text_muted(palette)),
    );
    if redesign_btn(
        ui,
        palette,
        "Use latest for these\u{2026}",
        BtnOpts {
            small: true,
            disabled: busy,
            ..Default::default()
        },
    )
    .clicked()
        && !busy
    {
        orchestrator
            .wizard_state
            .step2
            .update_selected_confirm_latest_fallback_open = true;
    }
}

fn render_latest_fallback_confirm_inline(
    ui: &mut egui::Ui,
    orchestrator: &mut OrchestratorApp,
    palette: ThemePalette,
    busy: bool,
    body_action: &mut Option<Step2Action>,
) {
    ui.label(
        egui::RichText::new("Download the latest release instead for these mods?")
            .size(12.0)
            .family(egui::FontFamily::Name("poppins_light".into()))
            .color(redesign_text_muted(palette)),
    );
    if redesign_btn(
        ui,
        palette,
        "Yes, use latest",
        BtnOpts {
            primary: true,
            small: true,
            disabled: busy,
            ..Default::default()
        },
    )
    .clicked()
        && !busy
    {
        orchestrator
            .wizard_state
            .step2
            .update_selected_confirm_latest_fallback_open = false;
        if body_action.is_none() {
            *body_action = Some(Step2Action::AcceptLatestForExactVersionMisses);
        }
    }
    if redesign_btn(
        ui,
        palette,
        "No",
        BtnOpts {
            small: true,
            ..Default::default()
        },
    )
    .clicked()
    {
        orchestrator
            .wizard_state
            .step2
            .update_selected_confirm_latest_fallback_open = false;
    }
}

fn drawer_rect(ctx: &egui::Context) -> egui::Rect {
    let screen = ctx.content_rect();
    let w = drawer::drawer_width(screen.width(), DrawerWidth::Wide);
    egui::Rect::from_min_max(
        egui::pos2(
            screen.right() - w,
            screen.top() + REDESIGN_TITLEBAR_HEIGHT_PX,
        ),
        screen.max,
    )
}

fn maybe_emit_auto_check(orchestrator: &mut OrchestratorApp, action: &mut Option<Step2Action>) {
    let step2 = &mut orchestrator.wizard_state.step2;
    if step2.versions_ui.auto_check_pending && !update_pipeline_busy(step2) {
        step2.versions_ui.auto_check_pending = false;
        if action.is_none() {
            *action = Some(Step2Action::PreviewUpdateSelected);
        }
    }
}

fn subtitle_text(orchestrator: &OrchestratorApp, modlist_name: &str, mod_count: usize) -> String {
    let step2 = &orchestrator.wizard_state.step2;
    let mods_word = if mod_count == 1 { "mod" } else { "mods" };
    let status = if step2.update_selected_check_running {
        format!(
            "checking {} of {}",
            step2.update_selected_check_done_count, step2.update_selected_check_total_count
        )
    } else if let Some(checked_at) = step2.update_selected_last_checked_at.as_deref() {
        format!("checked {checked_at}")
    } else {
        "not checked yet".to_string()
    };
    format!("{modlist_name} \u{00B7} {mod_count} {mods_word} \u{00B7} {status}")
}

const FORGET_LOGS_LINK: &str = "Forget imported logs";

fn log_strip_text(n: usize, imported: bool) -> String {
    let word = if n == 1 { "mod" } else { "mods" };
    let verb = if n == 1 { "is" } else { "are" };
    if imported {
        format!("{n} {word} from your imported logs {verb} not on disk")
    } else {
        format!("{n} {word} {verb} not on disk yet")
    }
}

fn imported_missing_count(state: &WizardState) -> usize {
    if crate::app::app_step2_log::tracks_imported_logs(state) {
        state.step2.versions_ui.shown_missing_keys.len()
    } else {
        0
    }
}

const fn forget_link_enabled(step2: &Step2State) -> bool {
    !update_pipeline_busy(step2)
}

fn muted_strip_label(ui: &mut egui::Ui, palette: ThemePalette, text: impl Into<String>) {
    ui.label(
        egui::RichText::new(text)
            .size(12.0)
            .family(egui::FontFamily::Name("poppins_light".into()))
            .color(redesign_text_muted(palette)),
    );
}

fn render_log_strip(
    ui: &mut egui::Ui,
    orchestrator: &mut OrchestratorApp,
    palette: ThemePalette,
    n: usize,
) {
    let logged = imported_missing_count(&orchestrator.wizard_state);
    if logged == 0 {
        muted_strip_label(ui, palette, log_strip_text(n, false));
        ui.add_space(8.0);
        return;
    }
    let step2 = &orchestrator.wizard_state.step2;
    let enabled = forget_link_enabled(step2);
    let confirm_open = step2.versions_ui.forget_logs_confirm_open;
    ui.horizontal(|ui| {
        if confirm_open {
            render_forget_logs_confirm_inline(ui, orchestrator, palette, !enabled);
        } else {
            ui.spacing_mut().item_spacing.x = 0.0;
            muted_strip_label(ui, palette, log_strip_text(logged, true));
            muted_strip_label(ui, palette, " \u{00B7} ");
            if forget_link(ui, palette, FORGET_LOGS_LINK, enabled).clicked() && enabled {
                orchestrator
                    .wizard_state
                    .step2
                    .versions_ui
                    .forget_logs_confirm_open = true;
            }
        }
    });
    ui.add_space(8.0);
}

fn render_forget_logs_confirm_inline(
    ui: &mut egui::Ui,
    orchestrator: &mut OrchestratorApp,
    palette: ThemePalette,
    busy: bool,
) {
    muted_strip_label(
        ui,
        palette,
        "Forget imported logs? Your selections stay as they are.",
    );
    if redesign_btn(
        ui,
        palette,
        "Forget logs",
        BtnOpts {
            primary: true,
            small: true,
            disabled: busy,
            ..Default::default()
        },
    )
    .clicked()
        && !busy
    {
        orchestrator
            .wizard_state
            .step2
            .versions_ui
            .forget_logs_confirm_open = false;
        forget_imported_logs(orchestrator);
    }
    if redesign_btn(
        ui,
        palette,
        "Cancel",
        BtnOpts {
            small: true,
            ..Default::default()
        },
    )
    .clicked()
    {
        orchestrator
            .wizard_state
            .step2
            .versions_ui
            .forget_logs_confirm_open = false;
    }
}

fn forget_link(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    text: &str,
    enabled: bool,
) -> egui::Response {
    let font = egui::FontId::new(12.0, egui::FontFamily::Name("poppins_light".into()));
    let color = if enabled {
        redesign_accent(palette)
    } else {
        redesign_text_muted(palette)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font.clone(), color);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(galley.size(), sense);

    if ui.is_rect_visible(rect) {
        let painted_color = if enabled && response.hovered() {
            redesign_accent_hover(palette)
        } else {
            color
        };
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            text,
            font,
            painted_color,
        );
    }

    response
}

fn filter_chip_width(ui: &egui::Ui, label: &str, count: usize) -> f32 {
    let text = format!("{label} ({count})");
    let pad_x = 11.0_f32;
    let font = egui::FontId::new(12.0, egui::FontFamily::Name("poppins_light".into()));
    let galley = ui
        .painter()
        .layout_no_wrap(text, font, egui::Color32::WHITE);
    pad_x.mul_add(2.0, galley.size().x)
}

fn render_filter_row(
    ui: &mut egui::Ui,
    orchestrator: &mut OrchestratorApp,
    palette: ThemePalette,
    view: &VersionsView,
) {
    let missing_count = orchestrator
        .wizard_state
        .step2
        .versions_ui
        .shown_missing_keys
        .len();
    let missing_chip =
        (missing_count > 0).then_some((MISSING_FROM_LOGS_PILL, missing_count, ChipPick::Missing));
    let chips: Vec<(&str, usize, ChipPick)> = missing_chip
        .into_iter()
        .chain([
            (
                "Fetch",
                view.fetch_count,
                ChipPick::Filter(VersionsChip::Fetch),
            ),
            (
                "Attention",
                view.attention_count,
                ChipPick::Filter(VersionsChip::Attention),
            ),
            (
                "Locked",
                view.locked_count,
                ChipPick::Filter(VersionsChip::Locked),
            ),
            ("All", view.cards.len(), ChipPick::Filter(VersionsChip::All)),
        ])
        .collect();
    let item_spacing = 10.0_f32;
    let pills_width: f32 = chips
        .iter()
        .map(|(label, count, _)| filter_chip_width(ui, label, *count))
        .sum();
    let gaps = item_spacing * f32::from(u16::try_from(chips.len()).unwrap_or(u16::MAX));
    let search_box_width = (ui.available_width() - pills_width - gaps).clamp(160.0, 280.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = item_spacing;
        render_search_box(
            ui,
            palette,
            &mut orchestrator.wizard_state.step2.versions_ui.search,
            search_box_width,
        );
        for (label, count, pick) in chips {
            let active = chip_active(&orchestrator.wizard_state.step2.versions_ui, pick);
            if render_filter_chip(ui, palette, label, count, active) {
                pick_chip(&mut orchestrator.wizard_state.step2, pick);
            }
        }
    });
    ui.add_space(12.0);
}

fn render_search_box(ui: &mut egui::Ui, palette: ThemePalette, search: &mut String, width: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (icon_rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 30.0), egui::Sense::hover());
        versions_icons::paint_search(
            ui.painter(),
            icon_rect.center(),
            redesign_text_faint(palette),
        );
        let margin = egui::Margin::symmetric(8, 4);
        redesign_text_input(
            ui,
            palette,
            InputOpts {
                edit: egui::TextEdit::singleline(search)
                    .hint_text(
                        egui::RichText::new("Search mods").color(redesign_text_faint(palette)),
                    )
                    .text_color(redesign_text_primary(palette))
                    .background_color(redesign_input_bg(palette))
                    .margin(margin)
                    .font(egui::FontId::new(
                        13.0,
                        egui::FontFamily::Name("poppins_light".into()),
                    )),
                margin,
                size: egui::vec2(width - 24.0, 30.0),
                border: None,
            },
        );
    });
}

fn render_filter_chip(
    ui: &mut egui::Ui,
    palette: ThemePalette,
    label: &str,
    count: usize,
    selected: bool,
) -> bool {
    let text = format!("{label} ({count})");
    let pad_x = 11.0_f32;
    let pad_y = 5.0_f32;
    let font = egui::FontId::new(12.0, egui::FontFamily::Name("poppins_light".into()));
    let color = if selected {
        redesign_pill_text(palette)
    } else {
        redesign_text_primary(palette)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.clone(), font.clone(), color);
    let size = egui::vec2(
        pad_x.mul_add(2.0, galley.size().x),
        pad_y.mul_add(2.0, galley.size().y),
    );
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let fill = if selected {
            redesign_accent(palette)
        } else {
            redesign_shell_bg(palette)
        };
        painter.rect_filled(rect, egui::CornerRadius::same(12), fill);
        if !selected {
            painter.rect_stroke(
                rect,
                egui::CornerRadius::same(12),
                egui::Stroke::new(1.5_f32, redesign_border_strong(palette)),
                egui::StrokeKind::Inside,
            );
        }
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            text,
            font,
            color,
        );
    }
    response.clicked()
}

fn render_card_list(
    ui: &mut egui::Ui,
    orchestrator: &mut OrchestratorApp,
    palette: ThemePalette,
    env: &CardListEnv<'_>,
    body_action: &mut Option<Step2Action>,
    anchor_for_menu: &mut Option<AnchorInfo>,
) {
    let view = env.view;
    let tiers = env.tiers;
    let busy = env.busy;
    let search = orchestrator
        .wizard_state
        .step2
        .versions_ui
        .search
        .trim()
        .to_ascii_lowercase();
    let versions_ui = &orchestrator.wizard_state.step2.versions_ui;
    let chip = versions_ui.chip;
    let missing = missing_filter(versions_ui);
    let card_inner_width = (ui.available_width() - 32.0).max(0.0);
    let selector_width = (card_inner_width * 0.46).clamp(260.0, 460.0);

    let pass = |card: &VersionCard| {
        card_passes(card, &search, chip, missing, || {
            versions_card::card_title(card)
        })
    };

    let fetch_cards: Vec<&VersionCard> = view
        .cards
        .iter()
        .filter(|c| matches!(c.status, versions_view::CardStatus::Fetch) && pass(c))
        .collect();
    let attention_cards: Vec<&VersionCard> = view
        .cards
        .iter()
        .filter(|c| matches!(c.status, versions_view::CardStatus::Attention) && pass(c))
        .collect();
    let in_sync_cards: Vec<&VersionCard> = view
        .cards
        .iter()
        .filter(|c| matches!(c.status, versions_view::CardStatus::InSync) && pass(c))
        .collect();

    let any_shown =
        !fetch_cards.is_empty() || !attention_cards.is_empty() || !in_sync_cards.is_empty();

    let mut ctx = ListRenderCtx {
        palette,
        selector_width,
        tiers,
        busy,
        body_action,
        anchor_for_menu,
    };

    egui::ScrollArea::vertical()
        .id_salt("versions_card_list")
        .auto_shrink([false, false])
        .min_scrolled_height(200.0)
        .show(ui, |ui| {
            render_group(ui, orchestrator, "FETCH NEEDED", &fetch_cards, &mut ctx);
            render_group(
                ui,
                orchestrator,
                "NEEDS ATTENTION",
                &attention_cards,
                &mut ctx,
            );
            render_group(ui, orchestrator, "IN SYNC", &in_sync_cards, &mut ctx);
            if !any_shown {
                ui.label(
                    egui::RichText::new("No mods match")
                        .size(13.0)
                        .family(egui::FontFamily::Name("poppins_light".into()))
                        .color(redesign_text_muted(palette)),
                );
            }
        });
}

struct ListRenderCtx<'a> {
    palette: ThemePalette,
    selector_width: f32,
    tiers: &'a mod_downloads::SourceTiers,
    busy: bool,
    body_action: &'a mut Option<Step2Action>,
    anchor_for_menu: &'a mut Option<AnchorInfo>,
}

fn render_group(
    ui: &mut egui::Ui,
    orchestrator: &mut OrchestratorApp,
    label: &str,
    cards: &[&VersionCard],
    ctx: &mut ListRenderCtx<'_>,
) {
    if cards.is_empty() {
        return;
    }
    ui.add_space(18.0);
    ui.label(
        egui::RichText::new(format!("{label} \u{00B7} {}", cards.len()))
            .size(11.0)
            .family(egui::FontFamily::Name("poppins_medium".into()))
            .color(redesign_text_faint(ctx.palette)),
    );
    ui.add_space(6.0);
    for card in cards {
        render_one_card(ui, orchestrator, card, ctx);
    }
}

fn render_one_card(
    ui: &mut egui::Ui,
    orchestrator: &mut OrchestratorApp,
    card: &VersionCard,
    ctx: &mut ListRenderCtx<'_>,
) {
    let versions_ui = &orchestrator.wizard_state.step2.versions_ui;
    let focused = versions_ui.focused_tp2.as_deref() == Some(card.tp2.as_str());
    let scroll_to_focus = focused && versions_ui.focus_scroll_pending;
    let event = versions_card::render(ui, ctx.palette, card, ctx.selector_width, ctx.busy, focused);
    if scroll_to_focus {
        ui.scroll_to_rect(event.rect, Some(egui::Align::Center));
        orchestrator
            .wizard_state
            .step2
            .versions_ui
            .focus_scroll_pending = false;
    }
    ui.add_space(6.0);

    if let Some(action) = event.action {
        route_card_action(ui, orchestrator, action, ctx);
    }

    let selector_clicked = event.selector_response.clicked();
    let kebab_clicked = event.kebab_response.clicked();

    if selector_clicked {
        if card.source_id.is_some() {
            orchestrator.wizard_state.step2.versions_ui.menu = Some(VersionsMenu::Sources {
                tp2: card.tp2.clone(),
            });
            ui.ctx().request_repaint();
        } else {
            let this_modlist_name = active_modlist_display_name(orchestrator);
            let form = versions_sheets::seed_source_form_for_card(
                ctx.tiers,
                card,
                None,
                &this_modlist_name,
            );
            orchestrator.wizard_state.step2.versions_ui.source_form = Some(form);
            versions_form::reset_dropdown_state(ui.ctx(), &card.tp2);
            orchestrator
                .wizard_state
                .step2
                .versions_ui
                .open_sheet(VersionsSheet::EditSource, card.tp2.clone());
        }
    }
    if kebab_clicked {
        let bookmark_label = versions_view::bookmark_label(&orchestrator.wizard_state, &card.tp2);
        orchestrator.wizard_state.step2.versions_ui.menu = Some(VersionsMenu::Kebab {
            tp2: card.tp2.clone(),
            bookmark_label,
        });
        ui.ctx().request_repaint();
    }

    let live_menu = orchestrator.wizard_state.step2.versions_ui.menu.as_ref();
    if card_owns_menu_anchor(live_menu, &card.tp2, MenuAnchorKind::Sources) {
        *ctx.anchor_for_menu = Some(AnchorInfo {
            rect: event.selector_rect,
            response: event.selector_response.clone(),
        });
    }
    if card_owns_menu_anchor(live_menu, &card.tp2, MenuAnchorKind::Kebab) {
        *ctx.anchor_for_menu = Some(AnchorInfo {
            rect: event.kebab_rect,
            response: event.kebab_response.clone(),
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuAnchorKind {
    Sources,
    Kebab,
}

#[must_use]
fn card_owns_menu_anchor(
    live_menu: Option<&VersionsMenu>,
    card_tp2: &str,
    kind: MenuAnchorKind,
) -> bool {
    match (live_menu, kind) {
        (Some(VersionsMenu::Sources { tp2 }), MenuAnchorKind::Sources)
        | (Some(VersionsMenu::Kebab { tp2, .. }), MenuAnchorKind::Kebab) => tp2 == card_tp2,
        _ => false,
    }
}

fn route_card_action(
    ui: &egui::Ui,
    orchestrator: &mut OrchestratorApp,
    action: Step2Action,
    ctx: &mut ListRenderCtx<'_>,
) {
    let versions_ui = &mut orchestrator.wizard_state.step2.versions_ui;
    if let Step2Action::DownloadUpdateFor { tp2 } = &action {
        if ctx.busy {
            versions_ui.toggle_queued(tp2);
            ui.ctx().request_repaint();
            return;
        }
        if ctx.body_action.is_none() {
            versions_ui.fetching_tp2 = Some(tp2.clone());
        }
    }
    if ctx.body_action.is_none() {
        *ctx.body_action = Some(action);
    }
}

#[derive(Default)]
struct FooterOutcome {
    action: Option<Step2Action>,
    close: bool,
    add_source: bool,
}

struct FooterCtx<'a> {
    fetch_count: usize,
    busy: bool,
    fetching: bool,
    flags: FooterFlags,
    report_text: &'a str,
    outcome: &'a mut FooterOutcome,
}

#[derive(Clone, Copy)]
struct FooterFlags {
    extract_progress: Option<(usize, usize)>,
    ticks_logged: bool,
    missing_scope: bool,
}

fn footer_flags(step2: &Step2State) -> FooterFlags {
    FooterFlags {
        extract_progress: step2
            .update_selected_extract_running
            .then_some(step2.update_selected_extract_progress)
            .flatten(),
        ticks_logged: crate::app::app_step2_log::fetch_set_ticks_logged(step2),
        missing_scope: step2.versions_ui.log_pending_scope,
    }
}

fn open_new_mod_sheet(ctx: &egui::Context, orchestrator: &mut OrchestratorApp) {
    let this_modlist_name = active_modlist_display_name(orchestrator);
    let versions_ui = &mut orchestrator.wizard_state.step2.versions_ui;
    versions_ui.menu = None;
    versions_ui.source_form = Some(versions_sheets::seed_new_mod_form(&this_modlist_name));
    versions_form::reset_dropdown_state(ctx, NEW_MOD_CARD_KEY);
    versions_ui.open_sheet(VersionsSheet::EditSource, NEW_MOD_CARD_KEY.to_string());
}

#[must_use]
pub(crate) fn footer_primary_label(
    fetch_count: usize,
    fetching: bool,
    extract_progress: Option<(usize, usize)>,
    ticks_logged: bool,
) -> String {
    if let Some((done, total)) = extract_progress {
        format!("Extracting {done} / {total}\u{2026}")
    } else if fetching {
        "Fetching\u{2026}".to_string()
    } else if fetch_count == 0 {
        "Nothing to fetch".to_string()
    } else {
        format!(
            "Fetch {fetch_count} mod{}{}",
            if fetch_count == 1 { "" } else { "s" },
            if ticks_logged {
                " & tick logged components"
            } else {
                ""
            }
        )
    }
}

const fn footer_fetch_action(missing_scope: bool) -> Step2Action {
    if missing_scope {
        Step2Action::DownloadMissingFromLogs
    } else {
        Step2Action::DownloadUpdates
    }
}

fn render_footer(ui: &mut egui::Ui, palette: ThemePalette, footer: &mut FooterCtx<'_>) {
    let fetch_count = footer.fetch_count;
    let primary_label = footer_primary_label(
        fetch_count,
        footer.fetching,
        footer.flags.extract_progress,
        footer.flags.ticks_logged,
    );
    let primary_disabled = fetch_count == 0 || footer.busy;
    if redesign_btn(
        ui,
        palette,
        &primary_label,
        BtnOpts {
            primary: true,
            small: true,
            disabled: primary_disabled,
            ..Default::default()
        },
    )
    .clicked()
        && !primary_disabled
    {
        footer.outcome.action = Some(footer_fetch_action(footer.flags.missing_scope));
    }
    if redesign_btn(
        ui,
        palette,
        "Copy report",
        BtnOpts {
            small: true,
            ..Default::default()
        },
    )
    .clicked()
    {
        clipboard::copy(ui.ctx(), footer.report_text.to_string());
    }
    if redesign_btn(
        ui,
        palette,
        "Add source",
        BtnOpts {
            small: true,
            disabled: footer.busy,
            ..Default::default()
        },
    )
    .clicked()
        && !footer.busy
    {
        footer.outcome.add_source = true;
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if redesign_btn(
            ui,
            palette,
            "Close",
            BtnOpts {
                small: true,
                ..Default::default()
            },
        )
        .clicked()
        {
            footer.outcome.close = true;
        }
    });
}

fn render_open_menu(
    ctx: &egui::Context,
    orchestrator: &mut OrchestratorApp,
    palette: ThemePalette,
    env: &CardListEnv<'_>,
    action: &mut Option<Step2Action>,
    anchor: Option<AnchorInfo>,
) {
    let Some(menu) = orchestrator.wizard_state.step2.versions_ui.menu.clone() else {
        return;
    };
    let Some(anchor) = anchor else {
        orchestrator.wizard_state.step2.versions_ui.menu = None;
        return;
    };
    let tp2 = match &menu {
        VersionsMenu::Sources { tp2 } | VersionsMenu::Kebab { tp2, .. } => tp2.clone(),
    };
    let Some(card) = env.view.cards.iter().find(|c| c.tp2 == tp2) else {
        orchestrator.wizard_state.step2.versions_ui.menu = None;
        return;
    };
    let mut outcome = match menu {
        VersionsMenu::Sources { .. } => {
            let who = note_who(orchestrator);
            let sources_env = versions_menus::SourcesMenuEnv {
                card,
                busy: env.busy,
                who: &who,
                bounds: drawer_rect(ctx),
            };
            versions_menus::render_sources_menu(
                ctx,
                palette,
                anchor.rect,
                &anchor.response,
                &sources_env,
            )
        }
        VersionsMenu::Kebab { bookmark_label, .. } => {
            let kebab_env = versions_menus::KebabEnv {
                card,
                tiers: env.tiers,
                bookmark_label: bookmark_label.as_deref(),
            };
            versions_menus::render_kebab_menu(
                ctx,
                palette,
                anchor.rect,
                &anchor.response,
                &kebab_env,
                env.busy,
            )
        }
    };
    if outcome.action.is_some() && action.is_none() {
        if let Some(Step2Action::DownloadUpdateFor { tp2 }) = &outcome.action {
            orchestrator.wizard_state.step2.versions_ui.fetching_tp2 = Some(tp2.clone());
        }
        *action = outcome.action;
    }
    if outcome.open_sheet == Some(VersionsSheet::EditSource) {
        let this_modlist_name = active_modlist_display_name(orchestrator);
        let known = orchestrator.wizard_state.step2.versions_ui.known.as_ref();
        let form =
            versions_sheets::seed_source_form_for_card(env.tiers, card, known, &this_modlist_name);
        orchestrator.wizard_state.step2.versions_ui.source_form = Some(form);
    }
    if outcome.open_sheet == Some(VersionsSheet::Note)
        && let Some(seed) = outcome.note_seed.take()
    {
        let who = note_who(orchestrator);
        versions_sheets::seed_note_sheet(ctx, &tp2, seed, who);
    }
    if let Some(sheet) = outcome.open_sheet {
        versions_form::reset_dropdown_state(ctx, &tp2);
        orchestrator
            .wizard_state
            .step2
            .versions_ui
            .open_sheet(sheet, tp2);
    }
    if outcome.close {
        orchestrator.wizard_state.step2.versions_ui.menu = None;
    }
}

fn render_open_sheet(
    ctx: &egui::Context,
    orchestrator: &mut OrchestratorApp,
    palette: ThemePalette,
    drawer_rect: egui::Rect,
    busy: bool,
    escape_active: bool,
    action: &mut Option<Step2Action>,
) {
    let Some(sheet) = orchestrator.wizard_state.step2.versions_ui.sheet else {
        versions_sheets::clear_note_sheet(ctx);
        return;
    };
    let just_opened = std::mem::take(
        &mut orchestrator
            .wizard_state
            .step2
            .versions_ui
            .sheet_just_opened,
    );
    let current_tp2 = orchestrator
        .wizard_state
        .step2
        .versions_ui
        .sheet_tp2
        .clone()
        .unwrap_or_default();
    let outcome = match sheet {
        VersionsSheet::EditSource => {
            let ready = versions_sheets::editor_ready_for(&orchestrator.wizard_state.step2);
            if ready {
                let release_list =
                    std::mem::take(&mut orchestrator.wizard_state.step2.versions_ui.release_list);
                let env = versions_sheets::EditSourceEnv {
                    has_modlist_destination:
                        crate::app::mod_downloads::active_modlist_downloads_path().is_some(),
                    id_salt: "versions_sheet_edit",
                    busy,
                    logged_in: !orchestrator
                        .wizard_state
                        .github_auth_login
                        .trim()
                        .is_empty(),
                    release_list,
                    categories: cached_source_tiers(ctx).category_options(),
                };
                let result = versions_sheets::render_edit_source(
                    ctx,
                    palette,
                    drawer_rect,
                    &mut orchestrator.wizard_state.step2,
                    &env,
                    escape_active,
                );
                orchestrator.wizard_state.step2.versions_ui.release_list = env.release_list;
                result
            } else if just_opened {
                return;
            } else {
                versions_sheets::render_edit_source_unready(
                    ctx,
                    palette,
                    drawer_rect,
                    &mut orchestrator.wizard_state.step2,
                    escape_active,
                )
            }
        }
        VersionsSheet::Forks => versions_sheets::render_forks(
            ctx,
            palette,
            drawer_rect,
            &orchestrator.wizard_state.step2,
            escape_active,
        ),
        VersionsSheet::Note => {
            let note_env = versions_sheets::NoteEnv {
                sheet_error: orchestrator
                    .wizard_state
                    .step2
                    .versions_ui
                    .sheet_error
                    .as_deref(),
            };
            versions_sheets::render_note(ctx, palette, drawer_rect, escape_active, &note_env)
        }
    };
    apply_sheet_outcome(ctx, orchestrator, outcome, current_tp2, action);
}

fn apply_sheet_outcome(
    ctx: &egui::Context,
    orchestrator: &mut OrchestratorApp,
    outcome: versions_sheets::SheetOutcome,
    current_tp2: String,
    action: &mut Option<Step2Action>,
) {
    if outcome.action.is_some() && action.is_none() {
        *action = outcome.action;
    }
    if let Some(form) = outcome.seed_form {
        orchestrator.wizard_state.step2.versions_ui.source_form = Some(form);
    }
    if let Some(new_sheet) = outcome.open_sheet {
        versions_form::reset_dropdown_state(ctx, &current_tp2);
        orchestrator
            .wizard_state
            .step2
            .versions_ui
            .open_sheet(new_sheet, current_tp2);
    } else if outcome.close {
        orchestrator.wizard_state.step2.versions_ui.sheet = None;
        orchestrator.wizard_state.step2.versions_ui.sheet_tp2 = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::{LogPendingOrigin, Step2LogPendingDownload, Step2UpdateAsset};

    #[test]
    fn header_button_label_prefers_scanning_then_checking_then_fetching() {
        let mut step2 = Step2State::default();
        assert_eq!(header_button_label(&step2), "Check sources");

        step2.update_selected_extract_running = true;
        assert_eq!(header_button_label(&step2), "Fetching\u{2026}");

        step2.update_selected_extract_running = false;
        step2.update_selected_download_running = true;
        assert_eq!(header_button_label(&step2), "Fetching\u{2026}");

        step2.update_selected_extract_running = true;
        step2.update_selected_check_running = true;
        assert_eq!(header_button_label(&step2), "Checking\u{2026}");

        step2.is_scanning = true;
        assert_eq!(header_button_label(&step2), "Scanning\u{2026}");
    }

    fn sources(tp2: &str) -> VersionsMenu {
        VersionsMenu::Sources {
            tp2: tp2.to_string(),
        }
    }

    fn kebab(tp2: &str) -> VersionsMenu {
        VersionsMenu::Kebab {
            tp2: tp2.to_string(),
            bookmark_label: None,
        }
    }

    fn anchor_owner_after_frame(
        open_before: Option<VersionsMenu>,
        draw_order: &[&str],
        click: Option<(&str, MenuAnchorKind)>,
    ) -> (Option<VersionsMenu>, Option<(String, MenuAnchorKind)>) {
        let mut live = open_before;
        let mut owner = None;
        for tp2 in draw_order {
            if let Some((clicked_tp2, kind)) = click
                && clicked_tp2 == *tp2
            {
                live = Some(match kind {
                    MenuAnchorKind::Sources => sources(tp2),
                    MenuAnchorKind::Kebab => kebab(tp2),
                });
            }
            for kind in [MenuAnchorKind::Sources, MenuAnchorKind::Kebab] {
                if card_owns_menu_anchor(live.as_ref(), tp2, kind) {
                    owner = Some(((*tp2).to_string(), kind));
                }
            }
        }
        (live, owner)
    }

    #[test]
    fn clicking_a_card_above_the_open_menu_claims_the_anchor() {
        for kind in [MenuAnchorKind::Sources, MenuAnchorKind::Kebab] {
            let (live, owner) =
                anchor_owner_after_frame(Some(sources("a")), &["b", "a"], Some(("b", kind)));
            assert_eq!(owner, Some(("b".to_string(), kind)));
            assert!(card_owns_menu_anchor(live.as_ref(), "b", kind));
            for other in [MenuAnchorKind::Sources, MenuAnchorKind::Kebab] {
                assert!(!card_owns_menu_anchor(live.as_ref(), "a", other));
            }
        }
    }

    #[test]
    fn clicking_a_card_below_the_open_menu_claims_the_anchor() {
        for kind in [MenuAnchorKind::Sources, MenuAnchorKind::Kebab] {
            let (_, owner) =
                anchor_owner_after_frame(Some(kebab("a")), &["a", "b"], Some(("b", kind)));
            assert_eq!(owner, Some(("b".to_string(), kind)));
        }
    }

    #[test]
    fn clicking_the_open_cards_own_selector_keeps_its_anchor() {
        let (live, owner) = anchor_owner_after_frame(
            Some(sources("a")),
            &["b", "a", "c"],
            Some(("a", MenuAnchorKind::Sources)),
        );
        assert_eq!(live, Some(sources("a")));
        assert_eq!(owner, Some(("a".to_string(), MenuAnchorKind::Sources)));
    }

    #[test]
    fn sources_open_on_one_card_then_kebab_on_another_moves_the_anchor() {
        let (live, owner) = anchor_owner_after_frame(
            Some(sources("a")),
            &["b", "a"],
            Some(("b", MenuAnchorKind::Kebab)),
        );
        assert_eq!(live, Some(kebab("b")));
        assert_eq!(owner, Some(("b".to_string(), MenuAnchorKind::Kebab)));
        assert!(!card_owns_menu_anchor(
            live.as_ref(),
            "b",
            MenuAnchorKind::Sources
        ));
    }

    #[test]
    fn an_unclicked_frame_keeps_the_open_cards_anchor() {
        let (_, owner) = anchor_owner_after_frame(Some(kebab("a")), &["b", "a", "c"], None);
        assert_eq!(owner, Some(("a".to_string(), MenuAnchorKind::Kebab)));
        assert!(!card_owns_menu_anchor(None, "a", MenuAnchorKind::Sources));
    }

    fn queue_test_card(tp2: &str, can_fetch: bool, locked: bool) -> VersionCard {
        VersionCard {
            provider: None,
            tp2: tp2.to_string(),
            name: tp2.to_string(),
            status: versions_view::CardStatus::Fetch,
            dot: versions_view::CardDot::Update,
            status_line: String::new(),
            target: None,
            locked,
            offer: if can_fetch {
                FetchOffer::Fetch
            } else {
                FetchOffer::None
            },
            layer: "",
            rule_words: String::new(),
            selector_hover: String::new(),
            open_url: None,
            repo: None,
            source_id: None,
            sources: Vec::new(),
            fetching: None,
            queued: false,
        }
    }

    fn refetch_test_card(tp2: &str, locked: bool) -> VersionCard {
        VersionCard {
            status: versions_view::CardStatus::InSync,
            dot: versions_view::CardDot::Neutral,
            offer: FetchOffer::Refetch,
            ..queue_test_card(tp2, false, locked)
        }
    }

    #[test]
    fn next_queued_fetch_accepts_a_refetch_card() {
        let view = VersionsView {
            cards: vec![refetch_test_card("r", true), refetch_test_card("s", false)],
            fetch_count: 0,
            attention_count: 0,
            locked_count: 0,
            log_missing_count: 0,
        };
        let mut versions_ui = VersionsDrawerUi {
            fetch_queue: ["r", "s"].map(str::to_string).to_vec(),
            ..VersionsDrawerUi::default()
        };
        assert_eq!(
            next_queued_fetch(&mut versions_ui, &view).as_deref(),
            Some("s")
        );
        assert_eq!(versions_ui.fetch_queue.len(), 0);
    }

    #[test]
    fn next_queued_fetch_skips_unfetchable_and_pops_in_order() {
        let view = VersionsView {
            cards: vec![
                queue_test_card("x", true, false),
                queue_test_card("y", true, true),
                queue_test_card("z", false, false),
            ],
            fetch_count: 0,
            attention_count: 0,
            locked_count: 0,
            log_missing_count: 0,
        };
        let mut versions_ui = VersionsDrawerUi {
            fetch_queue: ["y", "z", "x", "x"].map(str::to_string).to_vec(),
            ..VersionsDrawerUi::default()
        };
        assert_eq!(
            next_queued_fetch(&mut versions_ui, &view).as_deref(),
            Some("x")
        );
        assert_eq!(versions_ui.fetch_queue, vec!["x".to_string()]);

        versions_ui.fetch_queue.clear();
        assert_eq!(next_queued_fetch(&mut versions_ui, &view), None);
    }

    #[test]
    fn footer_primary_label_counts_fetches_then_downloads_then_archives() {
        assert_eq!(footer_primary_label(3, false, None, false), "Fetch 3 mods");
        assert_eq!(footer_primary_label(1, false, None, false), "Fetch 1 mod");
        assert_eq!(
            footer_primary_label(0, false, None, false),
            "Nothing to fetch"
        );
        assert_eq!(
            footer_primary_label(3, true, None, false),
            "Fetching\u{2026}"
        );
        assert_eq!(
            footer_primary_label(3, true, Some((12, 51)), false),
            "Extracting 12 / 51\u{2026}"
        );
    }

    fn pending(tp_file: &str, origin: LogPendingOrigin) -> Step2LogPendingDownload {
        Step2LogPendingDownload {
            game_tab: "BGEE".to_string(),
            tp_file: tp_file.to_string(),
            label: tp_file.to_string(),
            requested_version: None,
            origin,
        }
    }

    fn fetch_asset(tp_file: &str) -> Step2UpdateAsset {
        Step2UpdateAsset {
            resolved_repository: None,
            game_tab: "BGEE".to_string(),
            tp_file: tp_file.to_string(),
            label: tp_file.to_string(),
            source_id: "primary".to_string(),
            tag: "v1".to_string(),
            asset_name: format!("{tp_file}.zip"),
            asset_url: format!("https://example.test/{tp_file}.zip"),
            installed_source_ref: None,
        }
    }

    #[test]
    fn footer_names_the_tick_only_when_a_logged_missing_mod_is_fetched() {
        assert_eq!(
            footer_primary_label(3, false, None, true),
            "Fetch 3 mods & tick logged components"
        );
        assert_eq!(
            footer_primary_label(1, false, None, true),
            "Fetch 1 mod & tick logged components"
        );
        assert_eq!(footer_primary_label(3, false, None, false), "Fetch 3 mods");
        assert_eq!(
            footer_primary_label(3, true, None, true),
            "Fetching\u{2026}"
        );
        assert_eq!(
            footer_primary_label(0, false, None, true),
            "Nothing to fetch"
        );

        let mut step2 = Step2State {
            log_pending_downloads: vec![
                pending("SETUP-GONE.TP2", LogPendingOrigin::WeiduLog),
                pending("added.tp2", LogPendingOrigin::AddedMod),
            ],
            update_selected_update_assets: vec![fetch_asset("on-disk.tp2")],
            ..Step2State::default()
        };
        assert!(!crate::app::app_step2_log::fetch_set_ticks_logged(&step2));
        step2
            .update_selected_update_assets
            .push(fetch_asset("added.tp2"));
        assert!(!crate::app::app_step2_log::fetch_set_ticks_logged(&step2));
        step2
            .update_selected_update_assets
            .push(fetch_asset("SETUP-GONE.TP2"));
        assert!(crate::app::app_step2_log::fetch_set_ticks_logged(&step2));

        assert_eq!(
            footer_fetch_action(true),
            Step2Action::DownloadMissingFromLogs
        );
        assert_eq!(footer_fetch_action(false), Step2Action::DownloadUpdates);
    }

    fn settle_and_hold(step2: &mut Step2State) {
        settle_versions_scope(step2);
        hold_missing_keys(step2);
    }

    fn keys(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    #[test]
    fn the_missing_chip_shows_only_while_logged_mods_are_missing() {
        let mut step2 = Step2State {
            log_pending_downloads: vec![
                pending("SETUP-GONE.TP2", LogPendingOrigin::WeiduLog),
                pending("added.tp2", LogPendingOrigin::AddedMod),
            ],
            ..Step2State::default()
        };
        step2.versions_ui.log_pending_scope = true;
        settle_and_hold(&mut step2);
        assert!(step2.versions_ui.log_pending_scope);
        assert_eq!(step2.versions_ui.shown_missing_keys, keys(&["gone"]));

        step2
            .log_pending_downloads
            .retain(|entry| entry.origin == LogPendingOrigin::AddedMod);
        settle_and_hold(&mut step2);
        assert!(!step2.versions_ui.log_pending_scope);
        assert!(step2.versions_ui.shown_missing_keys.is_empty());
    }

    #[test]
    fn the_missing_chip_holds_while_the_pipeline_is_busy() {
        let mut step2 = Step2State {
            log_pending_downloads: vec![
                pending("SETUP-GONE.TP2", LogPendingOrigin::WeiduLog),
                pending("SETUP-LATER.TP2", LogPendingOrigin::WeiduLog),
            ],
            ..Step2State::default()
        };
        step2.versions_ui.log_pending_scope = true;
        settle_and_hold(&mut step2);
        let both = keys(&["gone", "later"]);
        assert_eq!(step2.versions_ui.shown_missing_keys, both);

        step2.update_selected_download_running = true;
        step2.log_pending_downloads.clear();
        settle_and_hold(&mut step2);
        assert!(step2.versions_ui.log_pending_scope);
        assert_eq!(step2.versions_ui.shown_missing_keys, both);

        step2.update_selected_download_running = false;
        step2.is_scanning = true;
        settle_and_hold(&mut step2);
        assert!(step2.versions_ui.log_pending_scope);
        assert_eq!(step2.versions_ui.shown_missing_keys, both);

        step2.is_scanning = false;
        step2.log_pending_downloads = vec![pending("SETUP-LATER.TP2", LogPendingOrigin::WeiduLog)];
        settle_and_hold(&mut step2);
        assert!(step2.versions_ui.log_pending_scope);
        assert_eq!(step2.versions_ui.shown_missing_keys, keys(&["later"]));
    }

    #[test]
    fn opening_on_missing_while_the_pipeline_is_busy_shows_the_missing_mods() {
        let mut step2 = Step2State {
            log_pending_downloads: vec![pending("SETUP-GONE.TP2", LogPendingOrigin::WeiduLog)],
            ..Step2State::default()
        };
        step2.update_selected_download_running = true;
        step2.versions_ui.log_pending_scope = true;

        settle_and_hold(&mut step2);

        assert_eq!(step2.versions_ui.shown_missing_keys, keys(&["gone"]));
    }

    #[test]
    fn the_missing_scope_lists_only_missing_mods() {
        let mut step2 = Step2State {
            log_pending_downloads: vec![
                pending("SETUP-GONE.TP2", LogPendingOrigin::WeiduLog),
                pending("added.tp2", LogPendingOrigin::AddedMod),
            ],
            ..Step2State::default()
        };
        step2.versions_ui.log_pending_scope = true;
        settle_and_hold(&mut step2);
        let missing = missing_filter(&step2.versions_ui);
        assert!(missing.is_some());

        let gone = queue_test_card("gone", true, false);
        let added = queue_test_card("added", true, false);
        let scanned = refetch_test_card("alpha", true);
        for chip in [
            VersionsChip::All,
            VersionsChip::Fetch,
            VersionsChip::Attention,
            VersionsChip::Locked,
        ] {
            assert!(card_passes(&gone, "", chip, missing, String::new));
            assert!(!card_passes(&added, "", chip, missing, String::new));
            assert!(!card_passes(&scanned, "", chip, missing, String::new));
        }
        assert!(card_passes(
            &gone,
            "go",
            VersionsChip::All,
            missing,
            String::new
        ));
        assert!(!card_passes(
            &gone,
            "zz",
            VersionsChip::All,
            missing,
            String::new
        ));

        assert!(card_passes(
            &scanned,
            "",
            VersionsChip::Locked,
            None,
            String::new
        ));
        assert!(!card_passes(
            &gone,
            "",
            VersionsChip::Locked,
            None,
            String::new
        ));
    }

    #[test]
    fn versions_search_matches_the_shown_title_as_well_as_the_name() {
        let card = refetch_test_card("cdtweaks", false);
        let shown = || "Tweaks Anthology (cdtweaks)".to_string();
        assert!(card_passes(
            &card,
            "tweaks anthology",
            VersionsChip::All,
            None,
            shown
        ));
        assert!(!card_passes(
            &card,
            "tweaks anthology",
            VersionsChip::All,
            None,
            String::new
        ));
    }

    #[test]
    fn the_footer_counts_only_missing_fetches_in_the_missing_scope() {
        let mut view = VersionsView {
            cards: vec![
                queue_test_card("gone", true, false),
                queue_test_card("on-disk", true, false),
                refetch_test_card("later", false),
            ],
            fetch_count: 0,
            attention_count: 0,
            locked_count: 0,
            log_missing_count: 0,
        };
        view.fetch_count = view
            .cards
            .iter()
            .filter(|card| matches!(card.status, versions_view::CardStatus::Fetch))
            .count();
        let missing = keys(&["gone", "later"]);
        assert_eq!(footer_fetch_count(&view, Some(&missing)), 1);
        assert_eq!(footer_fetch_count(&view, None), view.fetch_count);
    }

    #[test]
    fn the_forget_link_is_inert_while_the_pipeline_is_busy() {
        assert!(forget_link_enabled(&Step2State::default()));
        let busy_states = [
            Step2State {
                update_selected_download_running: true,
                ..Step2State::default()
            },
            Step2State {
                update_selected_check_running: true,
                ..Step2State::default()
            },
            Step2State {
                is_scanning: true,
                ..Step2State::default()
            },
        ];
        for step2 in &busy_states {
            assert!(!forget_link_enabled(step2));
        }
    }

    #[test]
    fn only_imported_logs_offer_the_forget_link() {
        let mut state = WizardState::default();
        state.step2.log_pending_downloads = vec![
            pending("SETUP-ADDED.TP2", LogPendingOrigin::AddedMod),
            pending("SETUP-GONE.TP2", LogPendingOrigin::WeiduLog),
        ];
        settle_and_hold(&mut state.step2);
        assert_eq!(imported_missing_count(&state), 1);
        assert_eq!(
            log_strip_text(1, true),
            "1 mod from your imported logs is not on disk"
        );

        state.step2.log_pending_downloads =
            vec![pending("SETUP-ADDED.TP2", LogPendingOrigin::AddedMod)];
        settle_and_hold(&mut state.step2);
        assert_eq!(imported_missing_count(&state), 0);
        assert_eq!(log_strip_text(1, false), "1 mod is not on disk yet");

        state.step2.log_pending_downloads =
            vec![pending("SETUP-GONE.TP2", LogPendingOrigin::WeiduLog)];
        settle_and_hold(&mut state.step2);
        state.step1.install_mode =
            crate::app::state::Step1State::INSTALL_MODE_EXACT_WEIDU_LOGS.to_string();
        assert_eq!(imported_missing_count(&state), 0);
        state.step1.install_mode = String::new();
        state.modlist_auto_build_active = true;
        assert_eq!(imported_missing_count(&state), 0);
    }

    #[test]
    fn closing_versions_cancels_the_forget_confirm() {
        let mut step2 = Step2State {
            update_selected_popup_open: true,
            ..Step2State::default()
        };
        step2.versions_ui.forget_logs_confirm_open = true;
        close_versions_drawer(&mut step2);
        assert!(!step2.versions_ui.forget_logs_confirm_open);
    }

    #[test]
    fn picking_another_chip_leaves_the_missing_scope() {
        let mut step2 = Step2State::default();
        step2.versions_ui.chip = VersionsChip::Attention;
        pick_chip(&mut step2, ChipPick::Missing);
        assert!(step2.versions_ui.log_pending_scope);
        assert!(chip_active(&step2.versions_ui, ChipPick::Missing));
        assert!(!chip_active(
            &step2.versions_ui,
            ChipPick::Filter(VersionsChip::Attention)
        ));

        for chip in [
            VersionsChip::Fetch,
            VersionsChip::Attention,
            VersionsChip::Locked,
            VersionsChip::All,
        ] {
            pick_chip(&mut step2, ChipPick::Missing);
            pick_chip(&mut step2, ChipPick::Filter(chip));
            assert!(!step2.versions_ui.log_pending_scope);
            assert_eq!(step2.versions_ui.chip, chip);
            assert!(chip_active(&step2.versions_ui, ChipPick::Filter(chip)));
            assert!(!chip_active(&step2.versions_ui, ChipPick::Missing));
        }
    }
}
