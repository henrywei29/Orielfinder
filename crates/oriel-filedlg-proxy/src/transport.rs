use super::*;
#[cfg(test)]
thread_local! {
    pub(super) static REPLY: Cell<Option<PickerResponse>> = const { Cell::new(None) };
    pub(super) static REQUEST: Cell<Option<PickerRequest>> = const { Cell::new(None) };
}
#[cfg(test)]
pub(super) fn exchange(request: &PickerRequest) -> Option<PickerResponse> {
    REQUEST.with(|slot| slot.set(Some(request.clone())));
    REPLY.with(Cell::take)
}
#[cfg(not(test))]
pub(super) fn exchange(req: &PickerRequest) -> Option<PickerResponse> {
    ipc::run(req).ok()
}
pub(super) mod ipc;
