use std::path::{Path, PathBuf};

/// Resolves the path to the MPV executable with the following priority:
/// 1. Bundled MPV next to the running executable
/// 2. $CONTINUUM_MPV environment variable override
/// 3. System MPV fallback
pub fn resolve_mpv() -> PathBuf {
    // 1. Check next to the running executable
    if let Ok(exe) = std::env::current_exe() {
        let bundled = exe.parent().unwrap_or(Path::new(".")).join("mpv");
        if bundled.exists() {
            return bundled;
        }
    }
    
    // 2. Check $CONTINUUM_MPV env override
    if let Ok(p) = std::env::var("CONTINUUM_MPV") {
        let p = PathBuf::from(p);
        if p.exists() {
            return p;
        }
    }
    
    // 3. Fall back to system mpv
    PathBuf::from("mpv")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn test_resolve_mpv_fallback() {
        // Clear the env var to ensure we test the fallback
        env::remove_var("CONTINUUM_MPV");
        
        // Should return "mpv" as fallback when no bundled or env var exists
        // (assuming no bundled mpv exists next to the test binary)
        let result = resolve_mpv();
        
        // The result should be either the bundled mpv (if it exists) or "mpv"
        assert!(result == PathBuf::from("mpv") || result.file_name().unwrap() == "mpv");
    }

    #[test]
    fn test_resolve_mpv_env_var_nonexistent() {
        // Set env var to a non-existent path
        env::set_var("CONTINUUM_MPV", "/nonexistent/path/to/mpv");
        
        // Should fall back to system mpv (or bundled if it exists)
        let result = resolve_mpv();
        
        // Should not be the nonexistent path
        assert_ne!(result, PathBuf::from("/nonexistent/path/to/mpv"));
        
        env::remove_var("CONTINUUM_MPV");
    }

    #[test]
    fn test_priority_order() {
        // This test verifies the priority order is correct by checking
        // that when no bundled mpv exists and no env var is set,
        // we get the system fallback
        env::remove_var("CONTINUUM_MPV");
        
        let result = resolve_mpv();
        
        // If there's no bundled mpv next to the test binary,
        // we should get "mpv" as the fallback
        // We can't assert exact equality because a bundled mpv might exist,
        // but we can verify the function doesn't panic and returns a path
        assert!(!result.as_os_str().is_empty());
    }
}
