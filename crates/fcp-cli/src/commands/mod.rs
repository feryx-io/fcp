//! Command handlers

pub mod call;
pub mod config;
pub mod context;
pub mod debug;
pub mod device;
pub mod phone;
pub mod registration;
pub mod system;
pub mod user;

/// A command's result as JSON or YAML when that output was asked for:
/// true when printed, false when the command should print its own table
/// or sentence. Without it a write command printed a sentence whatever
/// `--output` said, and a script could not read what it made.
pub fn structured<T: serde::Serialize>(format: &crate::OutputFormat, value: &T) -> bool {
    match format {
        crate::OutputFormat::Json => {
            crate::output::print_json(value);
            true
        }
        crate::OutputFormat::Yaml => {
            crate::output::print_yaml(value);
            true
        }
        crate::OutputFormat::Table => false,
    }
}
