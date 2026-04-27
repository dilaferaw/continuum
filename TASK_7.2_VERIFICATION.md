# Task 7.2 Verification

## Task Description
Update the scan button handler to spawn `scan_directory_with_progress()` on a background thread sending `BackgroundMsg::ScanProgress`

## Implementation Status: ✅ COMPLETE

### Changes Made

1. **Imports Added** (line 15):
   - `scan_directory_with_progress` - The new progress-reporting scan function
   - `ScanProgressEvent` - The event enum for progress updates

2. **Scan Button Handler Updated** (lines 920-960):
   - Spawns `std::thread::spawn()` to run scan on background thread
   - Calls `scan_directory_with_progress()` with progress callback
   - Handles both `ScanProgressEvent::Total` and `ScanProgressEvent::Progress` events
   - Sends `BackgroundMsg::ScanProgress` with `processed`, `total`, and `skipped` counts
   - Sends `BackgroundMsg::ScanDone` when scan completes

### Code Flow

```rust
scan_btn.connect_clicked(move |_| {
    // Show file chooser dialog
    let dialog = gtk::FileChooserDialog::new(...);
    
    dialog.connect_response(move |d, resp| {
        if resp == gtk::ResponseType::Accept {
            if let Some(path) = d.file().and_then(|f| f.path()) {
                // Clone necessary data for thread
                let path_clone = path.clone();
                let db_clone = (*db2).clone();
                let sender_clone = send2.clone();
                
                // Spawn background thread
                std::thread::spawn(move || {
                    if let Ok(conn) = init_database(&db_clone) {
                        // Call scan_directory_with_progress with callback
                        let _ = scan_directory_with_progress(&path_clone, &conn, |event| {
                            match event {
                                ScanProgressEvent::Total(total) => {
                                    // Send initial total count
                                    let _ = sender_clone.send(BackgroundMsg::ScanProgress {
                                        processed: 0,
                                        total,
                                        skipped: 0,
                                    });
                                }
                                ScanProgressEvent::Progress { processed, total, skipped } => {
                                    // Send progress updates
                                    let _ = sender_clone.send(BackgroundMsg::ScanProgress {
                                        processed,
                                        total,
                                        skipped,
                                    });
                                }
                            }
                        });
                        // Send completion message
                        let _ = sender_clone.send(BackgroundMsg::ScanDone);
                    }
                });
            }
        }
        d.close();
    });
    dialog.present();
});
```

### Message Flow

1. User clicks "Scan Folder" button
2. File chooser dialog appears
3. User selects folder and clicks "Scan"
4. Background thread spawns
5. Thread calls `scan_directory_with_progress()` with callback
6. Callback sends `BackgroundMsg::ScanProgress` messages via mpsc channel:
   - First message: `Total(n)` → `ScanProgress { processed: 0, total: n, skipped: 0 }`
   - Subsequent messages: `Progress { processed, total, skipped }`
7. When scan completes, thread sends `BackgroundMsg::ScanDone`
8. GTK main thread receives messages via `glib::timeout_add_local` poll loop

### Integration Points

- **Background Thread**: Uses `std::thread::spawn()` to avoid blocking GTK main thread
- **Message Channel**: Uses existing `std::sync::mpsc::SyncSender<BackgroundMsg>` channel
- **Progress Events**: Handles both `Total` and `Progress` variants of `ScanProgressEvent`
- **Completion Signal**: Sends `BackgroundMsg::ScanDone` after scan finishes

### Next Steps

Task 7.3 will implement the UI update logic in the poll loop to:
- Reveal the progress bar on first `ScanProgress` message
- Update progress bar fraction and label text
- Hide progress bar on `ScanDone` message
- Refresh sidebar after scan completes

## Verification

✅ Imports present: `scan_directory_with_progress`, `ScanProgressEvent`
✅ Background thread spawned with `std::thread::spawn()`
✅ Calls `scan_directory_with_progress()` with progress callback
✅ Sends `BackgroundMsg::ScanProgress` for each progress event
✅ Sends `BackgroundMsg::ScanDone` when scan completes
✅ No compilation errors (getDiagnostics returned clean)
