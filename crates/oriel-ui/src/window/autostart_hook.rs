#[cfg(not(feature = "release"))]
use super::*;
#[cfg(not(feature = "release"))]
use oriel_core::autostart::Action;
use oriel_core::{autostart, settings::SettingsStore};

const TASK_EXE: &str = "AutostartTaskExe";

/// Remembers which program the logon task starts, so a normal launch can tell
/// that it moved without opening Task Scheduler.
pub(super) fn record_task_exe(store: &SettingsStore, status: &autostart::Status) {
    if status.state == autostart::State::Unavailable {
        return;
    }
    let exe = status.task_exe.as_deref().unwrap_or("");
    if store
        .snapshot()
        .get_string(TASK_EXE)
        .as_deref()
        .unwrap_or("")
        != exe
    {
        let _ = store.set(TASK_EXE, exe.into());
    }
}

/// After the first frame: one string comparison, and a worker only for a moved program.
pub(super) fn follow_moved_program(store: &SettingsStore, log: &oriel_core::log::Logger) {
    let recorded = store.snapshot().get_string(TASK_EXE).unwrap_or_default();
    if !autostart::task_moved(&recorded) {
        return;
    }
    let (store, mut log) = (store.clone(), log.clone());
    let _ = std::thread::Builder::new()
        .name("oriel-autostart-repair".into())
        .spawn(move || {
            let _ = match autostart::repair_task() {
                Ok(changed) => log.info(&format!("autostart task repair changed={changed}")),
                Err(e) => log.error(&format!("autostart task repair: {e}")),
            };
            record_task_exe(&store, &autostart::state());
        });
}

#[cfg(not(feature = "release"))]
/// Shared diagnostics for the headless CLI and the hub's Dev operation.
pub fn run_autostart_action(action: Action, diag: &mut Diagnostics) -> io::Result<String> {
    let status = action.apply().inspect_err(|e| {
        diag.error(&format!("autostart {action:?}: {e}"));
    })?;
    let state = format!("{:?}", status.state);
    let on = status.state.on().to_string();
    let changeable = status.state.changeable().to_string();
    let command = status.command.as_deref().unwrap_or("");
    if action == Action::State {
        diag.event(
            "autostart_state",
            &[
                ("state", &state),
                ("on", &on),
                ("changeable", &changeable),
                ("command", command),
            ],
        );
    } else {
        diag.event("autostart_changed", &[("state", &state)]);
    }
    let result = format!("state={state} on={on} changeable={changeable} command={command}");
    diag.log.info(&format!("autostart {action:?} {result}"))?;
    Ok(result)
}
