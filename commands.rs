//! Commandes de cet onglet uniquement. L’hôte vérifie la fenêtre et la sélection.
use crate::*;
use crate::plugins::Plugin;
use tauri::AppHandle;

fn dispatch(invoke: tauri::ipc::Invoke<tauri::Wry>) -> bool {
    let handle: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
        remote::remote_settings,
        remote::remote_import,
        remote::remote_qr,
        remote::remote_save,
        remote::remote_probe,
        remote::remote_connect,
        remote::remote_quick,
        remote::remote_pair,
        remote::remote_disconnect,
        remote::remote_state,
        remote::developer::remote_dev_status,
        remote::developer::remote_dev_fetch,
        remote::developer::remote_dev_build,
        remote::developer::remote_dev_cancel,
        remote::developer::remote_dev_install,
        remote::developer::remote_dev_resume,
        remote::power::remote_wake,
        remote::power::remote_power,
        remote::screen::remote_screen_start,
        remote::screen::remote_screen_frame,
        remote::screen::remote_screen_resize,
        remote::screen::remote_screen_input,
        remote::screen::remote_screen_stop,
        remote::monitor::remote_metrics,
        remote::terminal::remote_shell,
        remote::terminal::remote_read,
        remote::terminal::remote_write,
        remote::terminal::remote_resize,
        remote::terminal::remote_close,
        remote::files::remote_list,
        remote::files::remote_change,
        remote::files::remote_transfer,
        remote::files::remote_cancel,
    ];
    handle(invoke)
}

fn setup(app: &AppHandle) {
    app.manage(remote::Remote::default());
}
fn transferring(app: &AppHandle) -> bool {
    app.try_state::<remote::Remote>().is_some_and(|s| s.transferring())
}

pub static REMOTE: Plugin = Plugin {
    dispatch: Some(dispatch),
    setup: Some(setup),
    hidden: Some(remote::screen::hidden),
    leave: Some(remote::leave),
    installing: Some(remote::developer::installing),
    transferring: Some(transferring),
    web: plugins::web::REMOTE,
    ..Plugin::new(modules::Module::Remote, modules::WIREGUARD)
};
