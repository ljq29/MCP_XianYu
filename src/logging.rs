use tracing_subscriber::EnvFilter;

pub fn effective_log_filter(rust_log: Option<&str>, configured_level: &str) -> String {
    if let Some(r) = rust_log.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        r.to_string()
    } else if !configured_level.trim().is_empty() {
        configured_level.trim().to_string()
    } else {
        "warn".to_string()
    }
}

pub fn init_logging(configured_level: &str) {
    let raw = effective_log_filter(std::env::var("RUST_LOG").ok().as_deref(), configured_level);
    let filter = EnvFilter::try_new(&raw).unwrap_or_else(|_| {
        eprintln!("[xianyu-mcp] invalid log filter {raw:?}, falling back to \"warn\"");
        EnvFilter::new("warn")
    });
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_log_wins_then_configured_then_warn_default() {
        assert_eq!(effective_log_filter(Some("debug"), "warn"), "debug");
        assert_eq!(effective_log_filter(Some("  info  "), "warn"), "info");
        assert_eq!(effective_log_filter(Some("  "), "info"), "info");
        assert_eq!(effective_log_filter(None, "debug"), "debug");
        assert_eq!(effective_log_filter(None, ""), "warn");
    }
}
