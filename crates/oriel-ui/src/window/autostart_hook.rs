use super::*;
use oriel_core::autostart::Action;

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
