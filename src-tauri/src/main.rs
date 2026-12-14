fn main() {
    cloudflared_ui::builder()
        .run(tauri::generate_context!())
        .expect("Impossibile avviare Cloudflared UI");
}
