//! Tauri commands for the desktop application

use crate::state::AppState;
use dlman_types::{Download, LinkInfo, Queue, QueueOptions, Settings, SiteCredential};
use std::path::PathBuf;
use tauri::{Manager, State};
use uuid::Uuid;

// ============================================================================
// Download Commands
// ============================================================================

/// Optional pre-probed info from batch import
#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub struct ProbedInfo {
    pub filename: Option<String>,
    pub size: Option<u64>,
    pub final_url: Option<String>,
}

/// Detect if a URL points to an HLS/DASH manifest.
fn is_streaming_url(url: &str) -> Option<&'static str> {
    // Check path component (ignore query params) for manifest extensions
    let path = url.split('?').next().unwrap_or(url).to_lowercase();
    if path.ends_with(".m3u8") || path.contains(".m3u8/") {
        Some("hls")
    } else if path.ends_with(".mpd") || path.contains(".mpd/") {
        Some("dash")
    } else {
        None
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn add_download(
    state: State<'_, AppState>,
    url: String,
    destination: String,
    queue_id: String,
    category_id: Option<String>,
    probed_info: Option<ProbedInfo>,
    start_later: Option<bool>,
    cookies: Option<String>,
) -> Result<Download, String> {
    tracing::info!("[add_download] URL={} start_later={:?}", &url, start_later);
    // Auto-detect HLS/DASH streaming URLs and route to the streaming pipeline.
    if let Some(_protocol) = is_streaming_url(&url) {
        let filename = probed_info.as_ref().and_then(|p| p.filename.clone());
        let auto_start = !start_later.unwrap_or(false);
        return state
            .with_core_async(|core| async move {
                core.download_hls_stream(
                    &url,
                    None,
                    filename,
                    None,
                    cookies.clone(),
                    None,
                    auto_start,
                )
                .await
            })
            .await;
    }

    let queue_uuid = Uuid::parse_str(&queue_id).map_err(|e| e.to_string())?;
    let category_uuid = category_id.map(|s| Uuid::parse_str(&s).map_err(|e| e.to_string())).transpose()?;
    let dest_path = PathBuf::from(destination);
    let auto_start = !start_later.unwrap_or(false);

    state
        .with_core_async(|core| async move { 
            let mut download = core.add_download(&url, dest_path, queue_uuid, category_uuid, cookies.clone(), auto_start).await?;

            // Apply probed info if provided (filename, size from dialog probe)
            if let Some(info) = probed_info {
                let mut updated = false;
                // The dialog's filename is user-editable, so sanitize it, and run it
                // through the collision check — assigning it straight through let two
                // downloads point at the same file on disk.
                if let Some(filename) = info
                    .filename
                    .as_deref()
                    .and_then(dlman_core::filename::sanitize_filename)
                {
                    let filename = core
                        .unique_filename(&download.destination, &filename, Some(download.id))
                        .await;
                    if filename != download.filename {
                        download.filename = filename;
                        updated = true;
                    }
                }
                if let Some(size) = info.size {
                    download.size = Some(size);
                    updated = true;
                }
                if let Some(final_url) = info.final_url {
                    download.final_url = Some(final_url);
                    updated = true;
                }
                if updated {
                    core.download_manager.db().upsert_download(&download).await?;
                    // Emit update event so UI reflects the probed filename/size
                    core.emit(dlman_types::CoreEvent::DownloadUpdated {
                        download: download.clone(),
                    });
                }
            }
            
            Ok(download)
        })
        .await
}

/// Request for batch adding downloads
#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct BatchDownloadRequest {
    pub url: String,
    pub probed_info: Option<ProbedInfo>,
}

/// Add multiple downloads at once (batch import)
#[tauri::command(rename_all = "snake_case")]
pub async fn add_downloads_batch(
    state: State<'_, AppState>,
    downloads: Vec<BatchDownloadRequest>,
    destination: String,
    queue_id: String,
    category_id: Option<String>,
    start_immediately: Option<bool>,
) -> Result<Vec<Download>, String> {
    let queue_uuid = Uuid::parse_str(&queue_id).map_err(|e| e.to_string())?;
    let category_uuid = category_id.map(|s| Uuid::parse_str(&s).map_err(|e| e.to_string())).transpose()?;
    let dest_path = PathBuf::from(destination);
    let should_start = start_immediately.unwrap_or(false);

    state
        .with_core_async(|core| async move {
            let mut results = Vec::with_capacity(downloads.len());
            
            for req in downloads {
                let add_result = core.add_download(&req.url, dest_path.clone(), queue_uuid, category_uuid, None, should_start).await;
                
                match add_result {
                    Ok(mut download) => {
                        // Apply probed info if provided
                        if let Some(info) = req.probed_info {
                            let mut updated = false;
                            // Sanitized and de-duplicated for the same reason as the
                            // single-download path above.
                            if let Some(filename) = info
                                .filename
                                .as_deref()
                                .and_then(dlman_core::filename::sanitize_filename)
                            {
                                let filename = core
                                    .unique_filename(&download.destination, &filename, Some(download.id))
                                    .await;
                                if filename != download.filename {
                                    download.filename = filename;
                                    updated = true;
                                }
                            }
                            if let Some(size) = info.size {
                                download.size = Some(size);
                                updated = true;
                            }
                            if let Some(final_url) = info.final_url {
                                download.final_url = Some(final_url);
                                updated = true;
                            }
                            if updated {
                                core.download_manager.db().upsert_download(&download).await?;
                                // Emit update event so UI reflects the probed filename/size
                                core.emit(dlman_types::CoreEvent::DownloadUpdated {
                                    download: download.clone(),
                                });
                            }
                        }
                        results.push(download);
                    }
                    Err(e) => {
                        tracing::warn!("Failed to add download {}: {}", req.url, e);
                        // Continue with other downloads
                    }
                }
            }
            
            Ok(results)
        })
        .await
}

#[tauri::command]
pub async fn pause_download(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    state
        .with_core_async(|core| async move { core.pause_download(uuid).await })
        .await
}

#[tauri::command]
pub async fn resume_download(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    state
        .with_core_async(|core| async move { core.resume_download(uuid).await })
        .await
}

#[tauri::command]
pub async fn retry_download(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    state
        .with_core_async(|core| async move { core.retry_download(uuid).await })
        .await
}

#[tauri::command]
pub async fn cancel_download(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    state
        .with_core_async(|core| async move { core.cancel_download(uuid).await })
        .await
}

/// Start an HLS/DASH media download (called after user approves in dialog).
/// This is the second half of the unified pipeline:
/// 1. Extension sends media → server shows dialog (handle_media_download)
/// 2. User clicks Download → frontend calls this command
/// 3. This calls core.download_hls_stream() to begin segment downloading
#[tauri::command(rename_all = "snake_case")]
pub async fn start_media_download(
    state: State<'_, AppState>,
    master_url: String,
    protocol: String,
    variant_index: Option<usize>,
    filename: Option<String>,
    page_title: Option<String>,
    cookies: Option<String>,
    referrer: Option<String>,
    start_later: Option<bool>,
) -> Result<dlman_types::Download, String> {
    tracing::info!(
        "[start_media_download] protocol={} variant={:?} start_later={:?}",
        protocol, variant_index, start_later,
    );
    if protocol != "hls" && protocol != "dash" {
        return Err(format!("Unsupported media protocol: {}", protocol));
    }
    let auto_start = !start_later.unwrap_or(false);
    state
        .with_core_async(|core| async move {
            core.download_hls_stream(
                &master_url,
                variant_index,
                filename,
                page_title,
                cookies,
                referrer,
                auto_start,
            )
            .await
        })
        .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn delete_download(
    state: State<'_, AppState>,
    id: String,
    delete_file: bool,
) -> Result<(), String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    state
        .with_core_async(|core| async move { core.delete_download(uuid, delete_file).await })
        .await
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct DownloadUpdates {
    pub speed_limit: Option<Option<u64>>,
    pub category_id: Option<Option<String>>,
    pub destination: Option<String>,
}

#[tauri::command]
pub async fn update_download(
    state: State<'_, AppState>,
    id: String,
    updates: DownloadUpdates,
) -> Result<(), String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    state
        .with_core_async(|core| async move {
            // Update speed limit for running downloads
            if let Some(speed_limit) = updates.speed_limit {
                core.update_download_speed_limit(uuid, speed_limit).await?;
            }

            // Get download for other updates
            let mut download = core.get_download(uuid).await?;
            let mut needs_db_update = false;

            // Update category in database
            if let Some(category_id) = updates.category_id {
                download.category_id = category_id.map(|s| Uuid::parse_str(&s)).transpose().unwrap_or(None);
                needs_db_update = true;
            }
            
            // Update destination
            if let Some(destination) = updates.destination {
                download.destination = PathBuf::from(destination);
                needs_db_update = true;
            }
            
            if needs_db_update {
                core.download_manager.db().upsert_download(&download).await?;
            }
            Ok(())
        })
        .await
}

#[tauri::command]
pub async fn get_downloads(state: State<'_, AppState>) -> Result<Vec<Download>, String> {
    state
        .with_core_async(|core| async move { core.get_all_downloads().await })
        .await
}

#[tauri::command]
pub async fn probe_links(
    state: State<'_, AppState>,
    urls: Vec<String>,
) -> Result<Vec<LinkInfo>, String> {
    state
        .with_core_async(|core| async move { Ok(core.probe_links(urls).await) })
        .await
}

// ============================================================================
// Queue Commands
// ============================================================================

#[tauri::command]
pub async fn get_queues(state: State<'_, AppState>) -> Result<Vec<Queue>, String> {
    state
        .with_core_async(|core| async move { Ok(core.get_queues().await) })
        .await
}

#[tauri::command]
pub async fn create_queue(
    state: State<'_, AppState>,
    name: String,
    options: QueueOptions,
) -> Result<Queue, String> {
    state
        .with_core_async(|core| async move { core.create_queue(&name, options).await })
        .await
}

#[tauri::command]
pub async fn update_queue(
    state: State<'_, AppState>,
    id: String,
    options: QueueOptions,
) -> Result<Queue, String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    state
        .with_core_async(|core| async move { core.update_queue(uuid, options).await })
        .await
}

#[tauri::command]
pub async fn delete_queue(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    state
        .with_core_async(|core| async move { core.delete_queue(uuid).await })
        .await
}

#[tauri::command]
pub async fn start_queue(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    state
        .with_core_async(|core| async move { core.start_queue(uuid).await })
        .await
}

#[tauri::command]
pub async fn stop_queue(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    state
        .with_core_async(|core| async move { core.stop_queue(uuid).await })
        .await
}

/// Queue info with schedule timing
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueScheduleInfo {
    pub queue_id: String,
    pub seconds_until_start: Option<u64>,
}

/// Get schedule info for all queues with time until next start
#[tauri::command]
pub async fn get_queue_schedules(state: State<'_, AppState>) -> Result<Vec<QueueScheduleInfo>, String> {
    state
        .with_core_async(|core| async move {
            let queues = core.get_queues().await;
            Ok(queues.iter().map(|q| QueueScheduleInfo {
                queue_id: q.id.to_string(),
                seconds_until_start: core.get_time_until_next_start(q),
            }).collect())
        })
        .await
}

// ============================================================================
// Settings Commands
// ============================================================================

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Result<Settings, String> {
    state
        .with_core_async(|core| async move { Ok(core.get_settings().await) })
        .await
}

#[tauri::command]
pub async fn update_settings(
    state: State<'_, AppState>,
    settings: Settings,
) -> Result<(), String> {
    tracing::info!("update_settings called with default_segments={}", settings.default_segments);
    state
        .with_core_async(|core| async move { core.update_settings(settings).await })
        .await
}

// ============================================================================
// Credentials Commands
// ============================================================================

#[tauri::command]
pub async fn get_credentials(state: State<'_, AppState>) -> Result<Vec<SiteCredential>, String> {
    state
        .with_core_async(|core| async move { core.get_all_credentials().await })
        .await
}

#[tauri::command]
pub async fn add_credential(
    state: State<'_, AppState>,
    credential: SiteCredential,
) -> Result<SiteCredential, String> {
    state
        .with_core_async(|core| async move { core.upsert_credential(credential).await })
        .await
}

#[tauri::command]
pub async fn update_credential(
    state: State<'_, AppState>,
    credential: SiteCredential,
) -> Result<SiteCredential, String> {
    state
        .with_core_async(|core| async move { core.upsert_credential(credential).await })
        .await
}

#[tauri::command]
pub async fn delete_credential(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    state
        .with_core_async(|core| async move { core.delete_credential(uuid).await })
        .await
}

// ============================================================================
// Data Commands
// ============================================================================

#[tauri::command]
pub async fn export_data(state: State<'_, AppState>) -> Result<String, String> {
    state
        .with_core_async(|core| async move { core.export_data().await })
        .await
}

#[tauri::command]
pub async fn import_data(state: State<'_, AppState>, data: String) -> Result<(), String> {
    state
        .with_core_async(|core| async move { core.import_data(&data).await })
        .await
}

// ============================================================================
// File System Commands
// ============================================================================

#[tauri::command]
pub async fn show_in_folder(path: String) -> Result<(), String> {
    let path = PathBuf::from(&path);
    
    // Ensure path exists, if not try parent
    let path_to_show = if path.exists() {
        path.clone()
    } else if let Some(parent) = path.parent() {
        if parent.exists() {
            parent.to_path_buf()
        } else {
            return Err(format!("Path does not exist: {}", path.display()));
        }
    } else {
        return Err(format!("Path does not exist: {}", path.display()));
    };
    
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(&path_to_show)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    
    #[cfg(target_os = "windows")]
    {
        // On Windows, use /select with proper escaping
        let path_str = path_to_show.to_string_lossy().replace('/', "\\");
        std::process::Command::new("explorer")
            .args(["/select,", &path_str])
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    
    #[cfg(target_os = "linux")]
    {
        // Try xdg-open on the parent directory
        if let Some(parent) = path_to_show.parent() {
            std::process::Command::new("xdg-open")
                .arg(parent)
                .spawn()
                .map_err(|e| e.to_string())?;
        }
    }
    
    Ok(())
}

#[tauri::command]
pub async fn open_folder(path: String) -> Result<(), String> {
    let path = PathBuf::from(&path);
    
    // Ensure path exists
    if !path.exists() {
        // Try to create the directory if it doesn't exist
        std::fs::create_dir_all(&path).map_err(|e| format!("Failed to create directory: {}", e))?;
    }
    
    // Ensure we're opening a directory, not a file
    let folder_path = if path.is_file() {
        path.parent().unwrap_or(&path).to_path_buf()
    } else {
        path.clone()
    };
    
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&folder_path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    
    #[cfg(target_os = "windows")]
    {
        // Convert forward slashes to backslashes for Windows
        let path_str = folder_path.to_string_lossy().replace('/', "\\");
        std::process::Command::new("explorer")
            .arg(&path_str)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(&folder_path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    
    Ok(())
}

#[tauri::command]
pub async fn open_file(path: String) -> Result<(), String> {
    let path = PathBuf::from(&path);
    
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", &path.to_string_lossy()])
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(&path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    
    Ok(())
}

#[tauri::command]
pub async fn delete_file_only(path: String) -> Result<(), String> {
    let path = PathBuf::from(&path);
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub async fn file_exists(path: String) -> Result<bool, String> {
    let path = PathBuf::from(&path);
    Ok(path.exists())
}

/// Execute a post-download action (shutdown, sleep, hibernate, run_command)
#[tauri::command]
pub async fn execute_post_action(action: String, command: Option<String>) -> Result<(), String> {
    match action.as_str() {
        "none" => Ok(()),
        "notify" => Ok(()), // Handled on frontend via notifications
        "sleep" => {
            #[cfg(target_os = "macos")]
            {
                std::process::Command::new("pmset")
                    .args(["sleepnow"])
                    .spawn()
                    .map_err(|e| format!("Failed to sleep: {}", e))?;
            }
            #[cfg(target_os = "windows")]
            {
                std::process::Command::new("rundll32.exe")
                    .args(["powrprof.dll,SetSuspendState", "0", "1", "0"])
                    .spawn()
                    .map_err(|e| format!("Failed to sleep: {}", e))?;
            }
            #[cfg(target_os = "linux")]
            {
                std::process::Command::new("systemctl")
                    .args(["suspend"])
                    .spawn()
                    .map_err(|e| format!("Failed to sleep: {}", e))?;
            }
            Ok(())
        }
        "shutdown" => {
            #[cfg(target_os = "macos")]
            {
                std::process::Command::new("osascript")
                    .args(["-e", "tell application \"System Events\" to shut down"])
                    .spawn()
                    .map_err(|e| format!("Failed to shutdown: {}", e))?;
            }
            #[cfg(target_os = "windows")]
            {
                std::process::Command::new("shutdown")
                    .args(["/s", "/t", "30"])
                    .spawn()
                    .map_err(|e| format!("Failed to shutdown: {}", e))?;
            }
            #[cfg(target_os = "linux")]
            {
                std::process::Command::new("shutdown")
                    .args(["-h", "now"])
                    .spawn()
                    .map_err(|e| format!("Failed to shutdown: {}", e))?;
            }
            Ok(())
        }
        "hibernate" => {
            #[cfg(target_os = "macos")]
            {
                // macOS doesn't have true hibernate, use sleep instead
                std::process::Command::new("pmset")
                    .args(["sleepnow"])
                    .spawn()
                    .map_err(|e| format!("Failed to hibernate: {}", e))?;
            }
            #[cfg(target_os = "windows")]
            {
                std::process::Command::new("shutdown")
                    .args(["/h"])
                    .spawn()
                    .map_err(|e| format!("Failed to hibernate: {}", e))?;
            }
            #[cfg(target_os = "linux")]
            {
                std::process::Command::new("systemctl")
                    .args(["hibernate"])
                    .spawn()
                    .map_err(|e| format!("Failed to hibernate: {}", e))?;
            }
            Ok(())
        }
        "run_command" => {
            if let Some(cmd) = command {
                #[cfg(target_os = "windows")]
                {
                    std::process::Command::new("cmd")
                        .args(["/C", &cmd])
                        .spawn()
                        .map_err(|e| format!("Failed to run command: {}", e))?;
                }
                #[cfg(not(target_os = "windows"))]
                {
                    std::process::Command::new("sh")
                        .args(["-c", &cmd])
                        .spawn()
                        .map_err(|e| format!("Failed to run command: {}", e))?;
                }
                Ok(())
            } else {
                Err("No command provided".to_string())
            }
        }
        _ => Err(format!("Unknown action: {}", action)),
    }
}

/// Move a completed download file to a new destination
#[tauri::command(rename_all = "snake_case")]
pub async fn move_download_file(
    state: State<'_, AppState>,
    id: String,
    new_destination: String,
) -> Result<(), String> {
    let download_uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    let new_dest_path = PathBuf::from(&new_destination);
    
    // Get the download from core
    let download = state
        .with_core_async(|core| async move {
            core.get_download(download_uuid).await
        })
        .await
        .map_err(|e| e.to_string())?;
    
    // Build source and destination paths
    let source_path = PathBuf::from(&download.destination).join(&download.filename);
    let dest_file_path = new_dest_path.join(&download.filename);
    
    // Check if source file exists
    if !source_path.exists() {
        return Err(format!("Source file not found: {}", source_path.display()));
    }
    
    // Create destination directory if it doesn't exist
    if !new_dest_path.exists() {
        std::fs::create_dir_all(&new_dest_path)
            .map_err(|e| format!("Failed to create destination directory: {}", e))?;
    }
    
    // Move the file
    std::fs::rename(&source_path, &dest_file_path)
        .or_else(|_| {
            // If rename fails (cross-device), try copy + delete
            std::fs::copy(&source_path, &dest_file_path)?;
            std::fs::remove_file(&source_path)?;
            Ok::<_, std::io::Error>(())
        })
        .map_err(|e| format!("Failed to move file: {}", e))?;
    
    // Update the download's destination in the database and emit event
    let new_dest_clone = new_destination.clone();
    state
        .with_core_async(|core| async move {
            let mut updated_download = core.get_download(download_uuid).await?;
            updated_download.destination = PathBuf::from(new_dest_clone);
            core.download_manager.db().upsert_download(&updated_download).await?;
            
            // Emit event to update frontend
            core.emit(dlman_types::CoreEvent::DownloadUpdated {
                download: updated_download,
            });
            
            Ok(())
        })
        .await
        .map_err(|e| e.to_string())?;
    
    Ok(())
}

// ============================================================================
// Window Commands
// ============================================================================

/// Show the add download popup window (for browser extension integration)
#[tauri::command]
pub async fn show_add_download_popup(
    app_handle: tauri::AppHandle,
    state: State<'_, AppState>,
    url: Option<String>,
) -> Result<(), String> {
    state.window_manager.show_add_download_popup(&app_handle, url)
}

/// Open DevTools for the main window (dev mode only)
#[cfg(any(debug_assertions, feature = "devtools"))]
#[tauri::command]
pub async fn open_devtools(app_handle: tauri::AppHandle) -> Result<(), String> {
    if let Some(window) = app_handle.get_webview_window("main") {
        window.open_devtools();
        Ok(())
    } else {
        Err("Main window not found".to_string())
    }
}

/// Stub for release builds without devtools
#[cfg(not(any(debug_assertions, feature = "devtools")))]
#[tauri::command]
pub async fn open_devtools(_app_handle: tauri::AppHandle) -> Result<(), String> {
    Err("DevTools not available in release builds".to_string())
}

/// Clear all downloads from the database (dev mode reset)
#[tauri::command]
pub async fn clear_all_downloads(state: State<'_, AppState>) -> Result<(), String> {
    state
        .with_core_async(|core| async move {
            // Get all downloads and delete them
            let downloads = core.get_all_downloads().await?;
            for download in downloads {
                core.download_manager.db().delete_download(download.id).await?;
            }
            Ok(())
        })
        .await
}

/// Convert a completed video download into a Premiere-ready H.264 MP4 sibling file.
#[tauri::command]
pub async fn convert_download_to_mp4(
    state: State<'_, AppState>,
    id: String,
) -> Result<String, String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| format!("Invalid UUID: {e}"))?;
    let path = state
        .with_core_async(|core| async move { core.convert_download_to_mp4(uuid).await })
        .await?;
    Ok(path.to_string_lossy().into_owned())
}

fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

/// Extract the bundled browser extension ("chrome", "firefox", or "safari") to a
/// user-accessible location and open/register it for one-click local installation.
#[tauri::command]
pub async fn install_local_extension(
    app_handle: tauri::AppHandle,
    browser: String,
) -> Result<String, String> {
    if browser == "safari" {
        #[cfg(not(target_os = "macos"))]
        {
            return Err("Safari extension is only available on macOS.".to_string());
        }
        #[cfg(target_os = "macos")]
        {
            let mut candidates: Vec<PathBuf> = Vec::new();
            if let Ok(res_dir) = app_handle.path().resource_dir() {
                candidates.push(res_dir.join("resources/extensions/safari/DLMan for Safari.app"));
                candidates.push(res_dir.join("extensions/safari/DLMan for Safari.app"));
            }
            if let Ok(cwd) = std::env::current_dir() {
                candidates.push(cwd.join("apps/desktop/src-tauri/resources/extensions/safari/DLMan for Safari.app"));
                candidates.push(cwd.join("src-tauri/resources/extensions/safari/DLMan for Safari.app"));
                candidates.push(cwd.join("resources/extensions/safari/DLMan for Safari.app"));
            }

            let source = candidates
                .into_iter()
                .find(|p| p.join("Contents/Info.plist").is_file())
                .ok_or_else(|| {
                    "Bundled Safari extension not found in this build. Use a macOS bundled DLMan release or run `pnpm build:macos:dmg`."
                        .to_string()
                })?;

            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .ok_or_else(|| "Could not determine HOME directory".to_string())?;
            let apps_dir = home.join("Applications");
            std::fs::create_dir_all(&apps_dir).map_err(|e| format!("Failed to create ~/Applications: {e}"))?;
            let dest = apps_dir.join("DLMan for Safari.app");
            if dest.exists() {
                let is_dlman_safari = std::fs::read_to_string(dest.join("Contents/Info.plist"))
                    .map(|s| s.contains("com.dlman.DLMan-for-Safari"))
                    .unwrap_or(false);
                if !is_dlman_safari {
                    return Err(format!(
                        "Refusing to overwrite unexpected app bundle at {}",
                        dest.display()
                    ));
                }
                std::fs::remove_dir_all(&dest)
                    .map_err(|e| format!("Failed to replace previous DLMan for Safari.app: {e}"))?;
            }
            // Use ditto to preserve bundle structure, symlinks, and code signatures.
            let status = std::process::Command::new("ditto")
                .arg(&source)
                .arg(&dest)
                .status()
                .map_err(|e| format!("Failed to copy Safari extension: {e}"))?;
            if !status.success() {
                return Err("Failed to copy DLMan for Safari.app".to_string());
            }

            // Ensure executable bits survive Tauri resource bundling.
            use std::os::unix::fs::PermissionsExt;
            for bin in [
                dest.join("Contents/MacOS/DLMan for Safari"),
                dest.join("Contents/PlugIns/DLMan for Safari Extension.appex/Contents/MacOS/DLMan for Safari Extension"),
            ] {
                if bin.is_file() {
                    let _ = std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755));
                }
            }
            let _ = std::process::Command::new("xattr").args(["-cr"]).arg(&dest).status();

            // Re-sign ad-hoc only if Tauri resource copying invalidated the bundle signature.
            let sig_ok = std::process::Command::new("codesign")
                .args(["--verify", "--deep", "--strict"])
                .arg(&dest)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !sig_ok {
                let _ = std::process::Command::new("codesign")
                    .args(["--force", "--deep", "--preserve-metadata=entitlements", "--sign", "-"])
                    .arg(&dest)
                    .status();
            }

            // Register the app with LaunchServices and the .appex with PlugInKit so Safari sees it immediately.
            let ls_status = std::process::Command::new(
                "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister",
            )
            .args(["-f"])
            .arg(&dest)
            .status()
            .map_err(|e| format!("Failed to register Safari app with LaunchServices: {e}"))?;
            if !ls_status.success() {
                return Err(format!("LaunchServices registration failed (exit {:?})", ls_status.code()));
            }
            let appex = dest.join("Contents/PlugIns/DLMan for Safari Extension.appex");
            let pk_status = std::process::Command::new("pluginkit")
                .args(["-a"])
                .arg(&appex)
                .status()
                .map_err(|e| format!("Failed to run pluginkit: {e}"))?;
            if !pk_status.success() {
                return Err(format!("pluginkit failed to register Safari extension (exit {:?})", pk_status.code()));
            }
            let open_status = std::process::Command::new("open")
                .arg("-a")
                .arg(&dest)
                .status()
                .map_err(|e| format!("Failed to launch DLMan for Safari.app: {e}"))?;
            if !open_status.success() {
                return Err(format!("Failed to open DLMan for Safari.app (exit {:?})", open_status.code()));
            }

            return Ok(dest.to_string_lossy().into_owned());
        }
    }

    let (res_sub, dev_sub, folder_name) = match browser.as_str() {
        "chrome" => ("chrome", "chrome-mv3", "DLMan-Extension-Chrome"),
        "firefox" => ("firefox", "firefox-mv2", "DLMan-Extension-Firefox"),
        _ => return Err(format!("Unsupported browser: {browser}")),
    };

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(res_dir) = app_handle.path().resource_dir() {
        candidates.push(res_dir.join("resources").join("extensions").join(res_sub));
        candidates.push(res_dir.join("extensions").join(res_sub));
    }
    // Dev-mode fallback when running from the source tree
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("apps/extension/dist").join(dev_sub));
        candidates.push(cwd.join("../extension/dist").join(dev_sub));
        candidates.push(cwd.join("../../apps/extension/dist").join(dev_sub));
    }

    let source = candidates
        .into_iter()
        .find(|p| p.join("manifest.json").is_file())
        .ok_or_else(|| {
            "Bundled extension not found in this build. Use a bundled DLMan release or build with `pnpm build:bundled`."
                .to_string()
        })?;

    // Use a stable app-managed directory (independent of the user's download folder) that is
    // still browsable in Chrome/Firefox's file picker.
    let base_dir: PathBuf = {
        #[cfg(target_os = "macos")]
        {
            std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join("Applications").join("DLMan Extensions"))
                .ok_or_else(|| "Could not determine HOME directory".to_string())?
        }
        #[cfg(not(target_os = "macos"))]
        {
            app_handle
                .path()
                .app_data_dir()
                .map(|d| d.join("extensions"))
                .map_err(|e| format!("Failed to resolve app data directory: {e}"))?
        }
    };
    let dest = base_dir.join(folder_name);
    if dest.exists() {
        let managed = dest.join(".dlman-managed").is_file()
            || std::fs::read_to_string(dest.join("manifest.json"))
                .map(|s| s.contains("DLMan"))
                .unwrap_or(false);
        if !managed {
            return Err(format!(
                "Refusing to overwrite non-DLMan directory at {}",
                dest.display()
            ));
        }
        std::fs::remove_dir_all(&dest)
            .map_err(|e| format!("Failed to replace previous extension folder: {e}"))?;
    }
    copy_dir_recursive(&source, &dest).map_err(|e| format!("Failed to extract extension: {e}"))?;
    let _ = std::fs::write(dest.join(".dlman-managed"), "dlman\n");

    let dest_str = dest.to_string_lossy().into_owned();
    let _ = open_folder(dest_str.clone()).await;
    Ok(dest_str)
}

fn manifest_version(dir: &std::path::Path) -> Option<String> {
    let raw = std::fs::read_to_string(dir.join("manifest.json")).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    val.get("version")?.as_str().map(|s| s.to_string())
}

fn managed_extension_base_dir(app_handle: &tauri::AppHandle) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let _ = app_handle;
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Applications").join("DLMan Extensions"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        app_handle.path().app_data_dir().ok().map(|d| d.join("extensions"))
    }
}

fn find_bundled_extension_dir(app_handle: &tauri::AppHandle, sub: &str) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(res_dir) = app_handle.path().resource_dir() {
        candidates.push(res_dir.join("resources").join("extensions").join(sub));
        candidates.push(res_dir.join("extensions").join(sub));
    }
    candidates.into_iter().find(|p| p.join("manifest.json").is_file())
}

/// Version string of the browser extension bundled inside this DLMan desktop build.
pub fn bundled_extension_version(app_handle: &tauri::AppHandle) -> Option<String> {
    find_bundled_extension_dir(app_handle, "chrome")
        .and_then(|p| manifest_version(&p))
        .or_else(|| Some(env!("CARGO_PKG_VERSION").to_string()))
}

/// Silently refresh any previously installed, `.dlman-managed` local extension folders
/// when DLMan updates to a newer version so Chrome/Firefox can reload straight into
/// the new extension without the user re-extracting folders manually.
pub fn sync_managed_extensions_on_startup(app_handle: tauri::AppHandle) {
    let Some(base_dir) = managed_extension_base_dir(&app_handle) else {
        return;
    };
    for (sub, folder_name) in [
        ("chrome", "DLMan-Extension-Chrome"),
        ("firefox", "DLMan-Extension-Firefox"),
    ] {
        let dest = base_dir.join(folder_name);
        if !dest.join(".dlman-managed").is_file() {
            continue;
        }
        let Some(src) = find_bundled_extension_dir(&app_handle, sub) else {
            continue;
        };
        let src_ver = manifest_version(&src);
        let dst_ver = manifest_version(&dest);
        if src_ver.is_some() && src_ver == dst_ver {
            continue;
        }
        if std::fs::remove_dir_all(&dest).is_ok() && copy_dir_recursive(&src, &dest).is_ok() {
            let _ = std::fs::write(dest.join(".dlman-managed"), "dlman\n");
            tracing::info!(
                "[extensions] Auto-synced {} ({:?} -> {:?})",
                folder_name,
                dst_ver,
                src_ver
            );
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            let dest = home.join("Applications").join("DLMan for Safari.app");
            let is_ours = std::fs::read_to_string(dest.join("Contents/Info.plist"))
                .map(|s| s.contains("com.dlman.DLMan-for-Safari"))
                .unwrap_or(false);
            if is_ours {
                let src = app_handle
                    .path()
                    .resource_dir()
                    .ok()
                    .map(|r| r.join("resources/extensions/safari/DLMan for Safari.app"))
                    .filter(|p| p.join("Contents/Info.plist").is_file());
                if let Some(src) = src {
                    let src_ext_ver = manifest_version(
                        &src.join("Contents/PlugIns/DLMan for Safari Extension.appex/Contents/Resources"),
                    );
                    let dst_ext_ver = manifest_version(
                        &dest.join("Contents/PlugIns/DLMan for Safari Extension.appex/Contents/Resources"),
                    );
                    if src_ext_ver.is_some() && src_ext_ver != dst_ext_ver {
                        if std::fs::remove_dir_all(&dest).is_ok()
                            && std::process::Command::new("ditto")
                                .arg(&src)
                                .arg(&dest)
                                .status()
                                .map(|s| s.success())
                                .unwrap_or(false)
                        {
                            let _ = std::process::Command::new("xattr").args(["-cr"]).arg(&dest).status();
                            let _ = std::process::Command::new(
                                "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister",
                            )
                            .args(["-f"])
                            .arg(&dest)
                            .status();
                            let _ = std::process::Command::new("pluginkit")
                                .args(["-a"])
                                .arg(dest.join("Contents/PlugIns/DLMan for Safari Extension.appex"))
                                .status();
                            tracing::info!(
                                "[extensions] Auto-synced DLMan for Safari.app ({:?} -> {:?})",
                                dst_ext_ver,
                                src_ext_ver
                            );
                        }
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ExtensionSetupStatus {
    pub extension_connected: bool,
    pub any_installed: bool,
    pub browsers_detected: Vec<String>,
    pub chrome_extracted: bool,
    pub chrome_installed: bool,
    pub firefox_extracted: bool,
    pub firefox_installed: bool,
    pub safari_installed: bool,
    pub safari_enabled: bool,
}

fn chromium_profile_has_dlman(user_data_dir: &std::path::Path) -> bool {
    let Ok(entries) = std::fs::read_dir(user_data_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name != "Default" && !name.starts_with("Profile ") {
            continue;
        }
        for pref_file in ["Preferences", "Secure Preferences"] {
            let fp = p.join(pref_file);
            if let Ok(text) = std::fs::read_to_string(&fp) {
                if text.contains("DLMan-Extension-Chrome")
                    || text.contains("dlman-extension-chrome")
                    || text.contains("DLMan - Download Manager")
                {
                    return true;
                }
            }
        }
    }
    false
}

fn firefox_profiles_have_dlman(profiles_root: &std::path::Path) -> bool {
    let Ok(entries) = std::fs::read_dir(profiles_root) else {
        return false;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        for file in ["extensions.json", "addons.json"] {
            if let Ok(text) = std::fs::read_to_string(p.join(file)) {
                if text.contains("dlman@ideyenovin.gmail.com") {
                    return true;
                }
            }
        }
    }
    false
}

#[tauri::command]
pub async fn check_extension_status(
    app_handle: tauri::AppHandle,
) -> Result<ExtensionSetupStatus, String> {
    let extension_connected = crate::browser_server::is_extension_connected();
    let base_dir = managed_extension_base_dir(&app_handle);
    let chrome_extracted = base_dir
        .as_ref()
        .map(|b| b.join("DLMan-Extension-Chrome").join("manifest.json").is_file())
        .unwrap_or(false);
    let firefox_extracted = base_dir
        .as_ref()
        .map(|b| b.join("DLMan-Extension-Firefox").join("manifest.json").is_file())
        .unwrap_or(false);

    let mut browsers_detected: Vec<String> = Vec::new();
    let mut chrome_installed = false;
    let mut firefox_installed = false;
    let mut safari_installed = false;
    let mut safari_enabled = false;

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            let app_support = home.join("Library/Application Support");
            let chromium_checks: &[(&str, &str, PathBuf)] = &[
                ("Chrome", "/Applications/Google Chrome.app", app_support.join("Google/Chrome")),
                ("Brave", "/Applications/Brave Browser.app", app_support.join("BraveSoftware/Brave-Browser")),
                ("Edge", "/Applications/Microsoft Edge.app", app_support.join("Microsoft Edge")),
            ];
            for (label, app_bundle, data_dir) in chromium_checks {
                if std::path::Path::new(app_bundle).exists() || data_dir.is_dir() {
                    browsers_detected.push((*label).to_string());
                    if chromium_profile_has_dlman(data_dir) {
                        chrome_installed = true;
                    }
                }
            }
            let ff_profiles = app_support.join("Firefox/Profiles");
            if std::path::Path::new("/Applications/Firefox.app").exists() || ff_profiles.is_dir() {
                browsers_detected.push("Firefox".to_string());
                if firefox_profiles_have_dlman(&ff_profiles) {
                    firefox_installed = true;
                }
            }
            if std::path::Path::new("/Applications/Safari.app").exists() {
                browsers_detected.push("Safari".to_string());
            }
            let safari_app = home.join("Applications/DLMan for Safari.app");
            safari_installed = safari_app.join("Contents/Info.plist").is_file();
            if safari_installed {
                if let Ok(out) = std::process::Command::new("pluginkit")
                    .args(["-m", "-i", "com.dlman.DLMan-for-Safari.Extension"])
                    .output()
                {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    // pluginkit prefixes enabled extensions with '+'
                    safari_enabled = stdout.lines().any(|l| l.trim_start().starts_with('+'));
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(local_app) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            let chromium_checks: &[(&str, PathBuf)] = &[
                ("Chrome", local_app.join("Google/Chrome/User Data")),
                ("Edge", local_app.join("Microsoft/Edge/User Data")),
                ("Brave", local_app.join("BraveSoftware/Brave-Browser/User Data")),
            ];
            for (label, data_dir) in chromium_checks {
                if data_dir.is_dir() {
                    browsers_detected.push((*label).to_string());
                    if chromium_profile_has_dlman(data_dir) {
                        chrome_installed = true;
                    }
                }
            }
        }
        if let Some(roaming) = std::env::var_os("APPDATA").map(PathBuf::from) {
            let ff_profiles = roaming.join("Mozilla/Firefox/Profiles");
            if ff_profiles.is_dir() {
                browsers_detected.push("Firefox".to_string());
                if firefox_profiles_have_dlman(&ff_profiles) {
                    firefox_installed = true;
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            let cfg = home.join(".config");
            let chromium_checks: &[(&str, PathBuf)] = &[
                ("Chrome", cfg.join("google-chrome")),
                ("Chromium", cfg.join("chromium")),
                ("Brave", cfg.join("BraveSoftware/Brave-Browser")),
                ("Edge", cfg.join("microsoft-edge")),
            ];
            for (label, data_dir) in chromium_checks {
                if data_dir.is_dir() {
                    browsers_detected.push((*label).to_string());
                    if chromium_profile_has_dlman(data_dir) {
                        chrome_installed = true;
                    }
                }
            }
            let ff_profiles = home.join(".mozilla/firefox");
            if ff_profiles.is_dir() {
                browsers_detected.push("Firefox".to_string());
                if firefox_profiles_have_dlman(&ff_profiles) {
                    firefox_installed = true;
                }
            }
        }
    }

    let any_installed = extension_connected || chrome_installed || firefox_installed || safari_enabled;

    Ok(ExtensionSetupStatus {
        extension_connected,
        any_installed,
        browsers_detected,
        chrome_extracted,
        chrome_installed,
        firefox_extracted,
        firefox_installed,
        safari_installed,
        safari_enabled,
    })
}
