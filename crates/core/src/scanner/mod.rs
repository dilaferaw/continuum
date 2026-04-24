pub mod parser;
pub mod file_scanner;
pub use parser::{ParsedVideo, parse_filename};
pub use file_scanner::{VideoFile, scan_directory};
