use tracing::warn;
use tauri::Manager;

use crate::app::controller::{AppController, AudioAction, HotkeyPlan};
use crate::app::state::AppState;
use crate::error::AppError;
use crate::game_input::{self, ToggleCapture};
use crate::hotkey::ptt_mode::press_to_toggle;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PttEdge {
    Press,
    Release,
    ToggleStop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PttAction {
    SpawnPress,
    SpawnRelease,
    SpawnToggleStopWorker,
    AudioToggle(AudioAction),
    NotifyIgnored {
        ptt_not_ready: bool,
        state: AppState,
    },
    Ignore(&'static str),
}

fn capture_take_open(toggle: ToggleCapture) -> bool {
    matches!(
        toggle,
        ToggleCapture::Starting | ToggleCapture::Active
    )
}

/// Unstick `Stopping` when the controller and latch disagree.
pub fn recover_stopping_on_press(app_state: AppState, toggle: ToggleCapture) -> bool {
    if toggle != ToggleCapture::Stopping {
        return false;
    }
    match app_state {
        AppState::Listening
        | AppState::Processing
        | AppState::Transcribing
        | AppState::Injecting => {
            warn!("ptt: recovering stuck Stopping while pipeline still active ({app_state:?})");
            game_input::reset_toggle_capture();
            true
        }
        AppState::Ready => {
            game_input::reset_ptt_hardware_latch();
            true
        }
        _ => false,
    }
}

pub fn handle_ptt_edge(
    edge: PttEdge,
    controller: &mut AppController,
    app: Option<&tauri::AppHandle>,
) -> Result<PttAction, AppError> {
    if edge == PttEdge::Press {
        if let Some(app) = app {
            if let Some(ctx) = app.try_state::<std::sync::Arc<crate::app::context::AppContext>>() {
                ctx.recover_stale_capture_gate(app);
            }
        }
    }

    let toggle = game_input::toggle_capture_state();
    let push_to_talk = controller.settings().push_to_talk;
    let toggle_mode = push_to_talk && press_to_toggle(controller.settings());
    let app_state = controller.status().state;

    match edge {
        PttEdge::ToggleStop => {
            if !game_input::begin_toggle_stop() {
                return Ok(PttAction::Ignore("toggle_stop rejected"));
            }
            return Ok(PttAction::SpawnToggleStopWorker);
        }
        PttEdge::Release => {
            if game_input::toggle_capture_active() && !controller.is_push_to_talk_active() {
                if game_input::begin_toggle_stop() {
                    return Ok(PttAction::SpawnRelease);
                }
            }
            match controller.plan_hotkey_released()? {
                HotkeyPlan::PttRelease => Ok(PttAction::SpawnRelease),
                _ => Ok(PttAction::Ignore("release ignored")),
            }
        }
        PttEdge::Press => {
            if toggle == ToggleCapture::Stopping {
                if recover_stopping_on_press(app_state, toggle) {
                    // Fall through with latch cleared (or hardware reset on Ready).
                } else {
                    return Ok(PttAction::Ignore("stopping"));
                }
            }

            let toggle = game_input::toggle_capture_state();

            if capture_take_open(toggle) {
                if toggle_mode {
                    if game_input::begin_toggle_stop() {
                        return Ok(PttAction::SpawnToggleStopWorker);
                    }
                    return Ok(PttAction::Ignore("stop rejected"));
                }
                if game_input::begin_toggle_stop() {
                    return Ok(PttAction::SpawnRelease);
                }
                return Ok(PttAction::Ignore("stop rejected"));
            }

            if toggle_mode && push_to_talk && app_state == AppState::Listening {
                if game_input::begin_toggle_stop() {
                    return Ok(PttAction::SpawnToggleStopWorker);
                }
                return Ok(PttAction::Ignore("stop rejected"));
            }

            let mut plan = controller.plan_hotkey_pressed()?;
            if matches!(plan, HotkeyPlan::None)
                && push_to_talk
                && controller.status().state == AppState::Listening
            {
                if let Some(app) = app {
                    if let Some(ctx) =
                        app.try_state::<std::sync::Arc<crate::app::context::AppContext>>()
                    {
                        ctx.force_cancel_listening(app);
                    }
                }
                plan = controller.plan_hotkey_pressed()?;
            }

            match plan {
                HotkeyPlan::None => Ok(PttAction::NotifyIgnored {
                    ptt_not_ready: push_to_talk && controller.status().state != AppState::Ready,
                    state: controller.status().state,
                }),
                HotkeyPlan::Toggle(action) => Ok(PttAction::AudioToggle(action)),
                HotkeyPlan::PttPress => {
                    if push_to_talk && !game_input::begin_toggle_start() {
                        controller.reset_ptt_active();
                        return Ok(PttAction::Ignore("begin_start rejected"));
                    }
                    Ok(PttAction::SpawnPress)
                }
                HotkeyPlan::PttRelease => {
                    if !game_input::begin_toggle_stop() {
                        return Ok(PttAction::Ignore("begin_stop rejected"));
                    }
                    Ok(PttAction::SpawnRelease)
                }
            }
        }
    }
}
