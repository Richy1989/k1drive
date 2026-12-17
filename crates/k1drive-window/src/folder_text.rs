//! A folder's path as the window writes it: the home folder, and what is under it, from `~`.

/// `path` with `home` written as `~`.
pub fn text(path: &str, home: &str) -> String {
    if home.is_empty() || home == "/" {
        return path.to_owned();
    }
    if path == home {
        return "~".to_owned();
    }
    match path.strip_prefix(home) {
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

/// The home folder of this user, as `HOME` says.
pub fn home() -> String {
    std::env::var("HOME").unwrap_or_default()
}

/// The last part of a path, or the path itself when it has none.
pub fn name(path: &str) -> &str {
    match path.trim_end_matches('/').rsplit_once('/') {
        Some((_, name)) if !name.is_empty() => name,
        _ => path,
    }
}

/// The folder a path is in.
pub fn parent(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some(("", _)) => "/",
        Some((folder, _)) => folder,
        None => ".",
    }
}

#[cfg(test)]
mod tests;
