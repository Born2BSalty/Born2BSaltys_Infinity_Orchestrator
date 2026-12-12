// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use eframe::egui;

const TOAST_QUEUE_CAP: usize = 8;

fn queue_id() -> egui::Id {
    egui::Id::unique("clipboard_pending_toasts")
}

fn enqueue_toast(ctx: &egui::Context, message: String) {
    ctx.memory_mut(|m| {
        let queue = m.data.get_temp_mut_or_default::<Vec<String>>(queue_id());
        if queue.len() < TOAST_QUEUE_CAP {
            queue.push(message);
        }
    });
}

pub fn copy(ctx: &egui::Context, text: impl Into<String>) {
    ctx.copy_text(text.into());
    enqueue_toast(ctx, "Copied to clipboard".to_string());
}

pub fn copy_with_message(ctx: &egui::Context, text: impl Into<String>, message: impl Into<String>) {
    ctx.copy_text(text.into());
    enqueue_toast(ctx, message.into());
}

#[must_use]
pub fn take_pending_toasts(ctx: &egui::Context) -> Vec<String> {
    ctx.memory_mut(|m| std::mem::take(m.data.get_temp_mut_or_default::<Vec<String>>(queue_id())))
}

#[cfg(test)]
mod tests {
    use eframe::egui;

    use super::{copy, copy_with_message, take_pending_toasts};

    fn has_copy_text(output: &egui::FullOutput, expected: &str) -> bool {
        output
            .platform_output
            .commands
            .iter()
            .any(|cmd| *cmd == egui::OutputCommand::CopyText(expected.to_string()))
    }

    #[test]
    fn copy_emits_copy_text_command() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            copy(ctx, "SOME-TEXT");
        });
        output.textures_delta.clear();
        assert!(
            has_copy_text(&output, "SOME-TEXT"),
            "expected CopyText(\"SOME-TEXT\") in platform output commands"
        );
    }

    #[test]
    fn copy_enqueues_default_toast() {
        let ctx = egui::Context::default();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            copy(ctx, "TEXT");
        })
        .drop_without_applying_deltas();
        let toasts = take_pending_toasts(&ctx);
        assert_eq!(toasts.len(), 1, "copy must enqueue exactly one toast");
        assert_eq!(
            toasts[0], "Copied to clipboard",
            "copy must enqueue the default message"
        );
    }

    #[test]
    fn copy_with_message_emits_copy_text_command() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            copy_with_message(ctx, "MSG-TEXT", "Custom message");
        });
        output.textures_delta.clear();
        assert!(
            has_copy_text(&output, "MSG-TEXT"),
            "expected CopyText(\"MSG-TEXT\") in platform output commands"
        );
    }

    #[test]
    fn copy_with_message_enqueues_given_message() {
        let ctx = egui::Context::default();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            copy_with_message(ctx, "TEXT", "Copied import code for \"My List\"");
        })
        .drop_without_applying_deltas();
        let toasts = take_pending_toasts(&ctx);
        assert_eq!(
            toasts.len(),
            1,
            "copy_with_message must enqueue exactly one toast"
        );
        assert_eq!(
            toasts[0], "Copied import code for \"My List\"",
            "copy_with_message must enqueue the provided message"
        );
    }

    #[test]
    fn take_pending_toasts_drains_the_queue() {
        let ctx = egui::Context::default();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            copy(ctx, "A");
            copy(ctx, "B");
        })
        .drop_without_applying_deltas();
        let first = take_pending_toasts(&ctx);
        assert_eq!(
            first.len(),
            2,
            "both toasts must be returned on first drain"
        );
        let second = take_pending_toasts(&ctx);
        assert_eq!(second.len(), 0, "queue must be empty after first drain");
    }

    #[test]
    fn cap_bounds_queue_at_eight() {
        let ctx = egui::Context::default();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            for i in 0..12_usize {
                copy(ctx, format!("text-{i}"));
            }
        })
        .drop_without_applying_deltas();
        let toasts = take_pending_toasts(&ctx);
        assert_eq!(
            toasts.len(),
            8,
            "queue must be capped at TOAST_QUEUE_CAP (8)"
        );
    }
}
