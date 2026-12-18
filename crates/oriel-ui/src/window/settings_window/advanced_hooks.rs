use super::*;
use oriel_core::json::json;
impl State {
    pub(super) fn advanced_state(&self) -> Value {
        let model = &self.advanced;
        let mut git = json!({"state":model.git.state()});
        if let Some(version) = model.git.version() {
            git["version"] = version.into();
        }
        json!({"git":git,
            "thumbs_isolated":{"enabled":advanced_page::isolated_thumbs_enabled(),"reason":language::strings().t(TextKey::Settings_IsolatedThumbsHybrid)},
            "default_fm":{"enabled":model.fm_enabled(),"reason":model.fm_text(),"busy":model.fm_busy,"is_default":model.fm.as_ref().is_some_and(|state| state.is_default),"leftovers":model.fm.as_ref().is_some_and(|state| state.leftovers)},
            "file_dialog":{"enabled":model.filedlg_enabled(),"reason":model.filedlg_text(),"busy":model.filedlg_busy,"is_on":model.filedlg_on()},
            "logs":model.paths.logs(),"dumps":model.paths.dumps(),"data":model.paths.data})
    }
}
