mod host_call;
mod job;
mod session;

#[allow(unused_imports)]
pub use host_call::EVENT_SIDECAR_EVENT;
pub(crate) use job::{assign_child_to_host_job, build_plugin_sidecar_base_env};
pub use job::is_process_elevated;
#[allow(unused_imports)]
pub use session::{
    broadcast_host_event_to_sidecars, ensure_sidecar_session, kill_all_sidecar_sessions,
    kill_sidecar_sessions, list_all_sidecar_sessions, list_sidecar_sessions, send_sidecar_session,
    spawn_sidecar_session, spawn_sidecar_session_with_events, SidecarRestartPolicy,
    SidecarSessionInfo,
};
