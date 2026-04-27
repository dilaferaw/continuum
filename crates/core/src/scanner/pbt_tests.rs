/// Property-based tests for Continuum v2 (tasks 20.2 – 20.5).
///
/// Properties tested:
///   P1 – Parser idempotence: parse_filename(f) == parse_filename(f)
///   P2 – Parser no-panic:    parse_filename(f) never panics for any UTF-8 string
///   P3 – Fallback movie non-empty title when fallback rule fires
///   P7 – Preference round-trip: set(k,v); get(k) == Some(v)
///   P8 – Scan cache idempotence: second scan with no FS changes → 0 new upserts
///   P9 – Scan cache invalidation: changed mtime/size → file is re-processed

#[cfg(test)]
mod pbt {
    use proptest::prelude::*;

    use crate::scanner::parser::{parse_filename, VideoType};
    use crate::database::{init_database, PreferencesRepository, ScanCacheRepository, ScanCacheEntry};

    // ── P1 & P2: parser idempotence and no-panic ─────────────────────────────

    proptest! {
        /// P2 — parse_filename never panics for any valid UTF-8 string.
        #[test]
        fn p2_parser_no_panic(s in ".*") {
            // Must not panic — result is ignored
            let _ = parse_filename(&s);
        }

        /// P1 — parse_filename is idempotent: calling it twice on the same
        /// input always returns the same result.
        #[test]
        fn p1_parser_idempotent(s in ".*") {
            let first  = parse_filename(&s);
            let second = parse_filename(&s);
            prop_assert_eq!(first, second);
        }
    }

    // ── P3: fallback movie title is non-empty ─────────────────────────────────

    proptest! {
        /// P3 — when parse_filename classifies a string as a Movie via the
        /// fallback rule (no episode pattern, no year), the extracted title
        /// must be non-empty.
        #[test]
        fn p3_fallback_movie_title_non_empty(s in "[\\p{L}][\\p{L}\\p{N} _-]{1,60}") {
            // Only check cases where the parser actually returns a Movie
            if let Some(parsed) = parse_filename(&s) {
                if let VideoType::Movie { title } = &parsed.video_type {
                    prop_assert!(!title.is_empty(),
                        "Movie title must be non-empty for input {:?}", s);
                }
            }
        }
    }

    // ── P7: preference round-trip ─────────────────────────────────────────────

    proptest! {
        /// P7 — set(k, v) followed by get(k) returns Some(v) for any
        /// non-empty key and value strings.
        #[test]
        fn p7_preference_round_trip(
            key   in "[a-z_]{1,32}",
            value in "[\\x20-\\x7E]{0,128}",
        ) {
            let conn = init_database(":memory:").expect("in-memory DB");
            let repo = PreferencesRepository::new(&conn);
            repo.set(&key, &value).expect("set failed");
            let got = repo.get(&key).expect("get failed");
            prop_assert_eq!(got, Some(value));
        }
    }

    // ── P8 & P9: scan cache idempotence and invalidation ─────────────────────

    proptest! {
        /// P8 — upserting the same ScanCacheEntry twice and then querying it
        /// returns the same entry (idempotent upsert).
        #[test]
        fn p8_scan_cache_upsert_idempotent(
            path  in "/[a-z]{1,16}/[a-z]{1,16}\\.mkv",
            size  in 1i64..10_000_000i64,
            mtime in 1_000_000i64..2_000_000_000i64,
        ) {
            let conn = init_database(":memory:").expect("in-memory DB");
            let repo = ScanCacheRepository::new(&conn);

            let entry = ScanCacheEntry {
                file_path:   path.clone(),
                file_size:   size,
                modified_at: mtime,
            };

            // First upsert
            repo.upsert(&entry).expect("first upsert");
            // Second upsert with identical data
            repo.upsert(&entry).expect("second upsert");

            let got = repo.get(&path).expect("get failed").expect("entry missing");
            prop_assert_eq!(got.file_path,   path);
            prop_assert_eq!(got.file_size,   size);
            prop_assert_eq!(got.modified_at, mtime);
        }

        /// P9 — after upserting an entry, upserting again with a different
        /// mtime causes get() to return the new mtime (cache invalidation).
        #[test]
        fn p9_scan_cache_invalidation(
            path   in "/[a-z]{1,16}/[a-z]{1,16}\\.mkv",
            size   in 1i64..10_000_000i64,
            mtime1 in 1_000_000i64..1_500_000_000i64,
            mtime2 in 1_500_000_001i64..2_000_000_000i64,
        ) {
            let conn = init_database(":memory:").expect("in-memory DB");
            let repo = ScanCacheRepository::new(&conn);

            repo.upsert(&ScanCacheEntry {
                file_path:   path.clone(),
                file_size:   size,
                modified_at: mtime1,
            }).expect("first upsert");

            // Simulate file change: new mtime
            repo.upsert(&ScanCacheEntry {
                file_path:   path.clone(),
                file_size:   size,
                modified_at: mtime2,
            }).expect("second upsert");

            let got = repo.get(&path).expect("get failed").expect("entry missing");
            prop_assert_eq!(got.modified_at, mtime2,
                "cache should reflect updated mtime");
        }
    }
}
