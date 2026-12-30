use tauri::{Builder, State, AppHandle, generate_handler, generate_context};

#[derive(Default)]
struct AppState; // dummy, not used

#[tauri::command]
async fn dummy_command(_state: State<'_, AppState>) -> Result<(), String> {
    Ok(())
}

fn main() {
    Builder::default()
        .invoke_handler(generate_handler![dummy_command])
        .run(generate_context!())
        .expect("error while running tauri application");
}