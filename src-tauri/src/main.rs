fn main() {
    cloudflared_ui::desktop_builder()
        .run(tauri::generate_context!())
        .expect("Impossibile avviare Cloudflared UI");
}
