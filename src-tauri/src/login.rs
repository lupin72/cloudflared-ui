use objc2_service_management::{SMAppService, SMAppServiceStatus as Status};

pub(crate) struct Login(pub fn() -> bool);

pub(crate) fn register() -> Login {
    // Never register a loose development executable or its host application.
    if !objc2::available!(macos = 13.0)
        || !std::env::current_exe()
            .is_ok_and(|path| path.parent().is_some_and(|p| p.ends_with("Contents/MacOS")))
    {
        return Login(|| false);
    }
    // SAFETY: macOS 13+ provides the main app singleton. The bindings manage
    // the lifetime of the retained service and the optional NSError.
    unsafe {
        let service = SMAppService::mainAppService();
        if service.status() == Status::NotRegistered {
            // Read back the effective status even if registration succeeded:
            // macOS may still require approval in System Settings.
            let _ = service.registerAndReturnError();
        }
        Login(|| SMAppService::mainAppService().status() == Status::Enabled)
    }
}

#[tauri::command]
pub(crate) fn login_enabled(login: tauri::State<'_, Login>) -> bool {
    (login.0)()
}
