//! Locations as the panels use them: local paths, server URLs (`sftp://name/path`), paths
//! inside archives, and the search results pseudo-location (`ui/lib.mjs`: parseRemote,
//! parentLocation, joinLocation, lastComponent, archiveOf…).

/// Pseudo-location of the "Feed to listbox" search results panel (never matches
/// [`parse_remote`]).
pub const SEARCH_LOCATION: &str = "search:results";

pub fn is_search_location(loc: &str) -> bool {
    loc == SEARCH_LOCATION
}

/// A server location: `scheme://server/path`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub scheme: String,
    pub server: String,
    /// Starts with "/", no trailing slash except the root.
    pub path: String,
}

const SCHEMES: [&str; 4] = ["sftp", "scp", "ftp", "ftps"];

/// Same rules as the backend's `parse_remote`: a known scheme (lower case), a non-empty server;
/// trailing slashes of the path dropped.
pub fn parse_remote(loc: &str) -> Option<Remote> {
    let (scheme, rest) = loc.split_once("://")?;
    if !SCHEMES.contains(&scheme) {
        return None;
    }
    let (server, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if server.is_empty() {
        return None;
    }
    let path = path.trim_end_matches('/');
    Some(Remote {
        scheme: scheme.to_string(),
        server: server.to_string(),
        path: if path.is_empty() { "/" } else { path }.to_string(),
    })
}

/// Any `scheme://` location (servers, and schemes fxfm does not open).
pub fn is_remote(location: &str) -> bool {
    let Some((scheme, _)) = location.split_once("://") else {
        return false;
    };
    let mut c = scheme.chars();
    c.next().is_some_and(|f| f.is_ascii_alphabetic())
        && c.all(|ch| ch.is_ascii_alphanumeric() || "+.-".contains(ch))
}

/// Root of the server `loc` is on (`sftp://m/`), or None for local paths.
pub fn remote_root(loc: &str) -> Option<String> {
    parse_remote(loc).map(|r| format!("{}://{}/", r.scheme, r.server))
}

/// `loc`'s server path on the connection `root` (`list_connections` root: its scheme wins).
pub fn on_root(root: &str, loc: &str) -> String {
    let path = parse_remote(loc).map_or_else(|| "/".to_string(), |r| r.path);
    format!("{root}{}", &path[1..])
}

/// Without trailing slashes; "/" and a server root ("sftp://m/") keep theirs.
pub(crate) fn trim_slash(loc: &str) -> String {
    if let Some(r) = parse_remote(loc) {
        return format!("{}://{}{}", r.scheme, r.server, r.path);
    }
    if loc.len() > 1 && loc.ends_with('/') {
        let t = loc.trim_end_matches('/');
        return if t.is_empty() { "/".into() } else { t.into() };
    }
    loc.to_string()
}

/// "/a/b" -> "/a"; "/" stays "/". On a server: "sftp://m/a" -> "sftp://m/", and the root ->
/// None. The search results list has no parent folder (its [..] goes back where the panel was).
pub fn parent_location(loc: &str) -> Option<String> {
    if is_search_location(loc) {
        return None;
    }
    if let Some(r) = parse_remote(loc) {
        let mut path = r.path.clone();
        while path.contains("//") {
            path = path.replace("//", "/");
        }
        if path == "/" {
            return None;
        }
        let up = &path[..path.rfind('/').unwrap_or(0)];
        return Some(format!(
            "{}://{}{}",
            r.scheme,
            r.server,
            if up.is_empty() { "/" } else { up }
        ));
    }
    let l = trim_slash(loc);
    Some(match l.rfind('/') {
        Some(i) if i > 0 => l[..i].to_string(),
        _ => "/".to_string(),
    })
}

pub fn join_location(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// "/a/b" -> "b"; "/" and a server root -> "".
pub fn last_component(loc: &str) -> String {
    let l = trim_slash(loc);
    if l == "/" || l.ends_with('/') {
        return String::new();
    }
    l[l.rfind('/').map_or(0, |i| i + 1)..].to_string()
}

/// The archive kind by name, as the backend's `ArchiveKind::from_name` decides it.
pub fn archive_kind_of(name: &str) -> Option<&'static str> {
    let n = name.to_lowercase();
    let ends = |s: &[&str]| s.iter().any(|x| n.ends_with(x));
    Some(if ends(&[".tar.gz", ".tgz"]) {
        "tgz"
    } else if ends(&[".tar.bz2", ".tbz2", ".tbz", ".tb2"]) {
        "tbz2"
    } else if ends(&[".tar.xz", ".txz"]) {
        "txz"
    } else if ends(&[".tar.zst", ".tzst"]) {
        "tzst"
    } else if ends(&[".gz"]) {
        "gz"
    } else if ends(&[".bz2"]) {
        "bz2"
    } else if ends(&[".xz"]) {
        "xz"
    } else if ends(&[".zst"]) {
        "zst"
    } else if ends(&[".tar"]) {
        "tar"
    } else if ends(ZIP_SUFFIXES) {
        "zip"
    } else if ends(&[".7z"]) {
        "7z"
    } else if ends(&[".iso"]) {
        "iso"
    } else if ends(&[".rar"]) {
        "rar"
    } else if ends(&[".cab"]) {
        "cab"
    } else {
        return None;
    })
}

/// Names opened as zip archives, as the backend's `ZIP_SUFFIXES`.
const ZIP_SUFFIXES: &[&str] = &[
    ".zip", ".jar", ".war", ".ear", ".apk", ".aab", ".ipa", ".xpi", ".whl", ".nupkg", ".vsix",
    ".cbz",
];

/// Files opened as archives by their content (Ctrl+PgDn), as the backend was told.
static BY_CONTENT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// `path` is an archive whatever its name says (the backend recognized its content).
pub fn add_content_archive(path: &str) {
    let mut v = BY_CONTENT.lock().unwrap_or_else(|e| e.into_inner());
    if !v.iter().any(|p| p == path) {
        v.push(path.to_string());
    }
}

/// Location prefix up to the first archive component, or None. By name (and files opened by
/// content): UI decisions, the backend decides.
pub fn archive_of(location: &str) -> Option<String> {
    let parts: Vec<&str> = location.split('/').collect();
    let by_content = BY_CONTENT.lock().unwrap_or_else(|e| e.into_inner());
    (1..=parts.len())
        .find(|&i| {
            !parts[i - 1].is_empty()
                && (archive_kind_of(parts[i - 1]).is_some()
                    || (!by_content.is_empty()
                        && by_content.iter().any(|p| *p == parts[..i].join("/"))))
        })
        .map(|i| parts[..i].join("/"))
}

/// "/Users/x/Docs/a" -> "~/Docs/a"; only an exact `home` prefix followed by "/" or the end
/// counts.
pub fn home_display(path: &str, home: &str) -> String {
    if home.is_empty() || home == "/" {
        return path.to_string();
    }
    if path == home {
        return "~".into();
    }
    match path.strip_prefix(home) {
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(scheme: &str, server: &str, path: &str) -> Option<Remote> {
        Some(Remote {
            scheme: scheme.into(),
            server: server.into(),
            path: path.into(),
        })
    }

    fn s(v: &str) -> Option<String> {
        Some(v.to_string())
    }

    #[test]
    fn parent_join_last() {
        assert_eq!(parent_location("/"), s("/"));
        assert_eq!(parent_location("/a/b"), s("/a"));
        assert_eq!(parent_location("/a"), s("/"));
        assert_eq!(parent_location("/a/b/"), s("/a"));
        assert_eq!(join_location("/", "x"), "/x");
        assert_eq!(join_location("/a", "x"), "/a/x");
        assert_eq!(last_component("/a/b"), "b");
        assert_eq!(last_component("/a/b/"), "b");
        assert_eq!(last_component("/"), "");
    }

    #[test]
    fn archive_kind_follows_the_rust_from_name_rules() {
        assert_eq!(archive_kind_of("A.ZIP"), Some("zip"));
        assert_eq!(archive_kind_of("x.tar"), Some("tar"));
        assert_eq!(archive_kind_of("x.tar.gz"), Some("tgz"));
        assert_eq!(archive_kind_of("x.TGZ"), Some("tgz"));
        assert_eq!(archive_kind_of("x.gz"), Some("gz"));
        assert_eq!(archive_kind_of("x.7z"), Some("7z"));
        assert_eq!(archive_kind_of("Disc.ISO"), Some("iso"));
        assert_eq!(archive_kind_of("x.rar"), Some("rar"));
        assert_eq!(archive_kind_of("i640.cab"), Some("cab"));
        assert_eq!(archive_kind_of("x.bz2"), Some("bz2"));
        assert_eq!(archive_kind_of("x.tar.zst"), Some("tzst"));
        assert_eq!(archive_kind_of("x.zst"), Some("zst"));
        assert_eq!(archive_kind_of("x.xz"), Some("xz"));
        assert_eq!(archive_kind_of("lib.JAR"), Some("zip"));
        assert_eq!(archive_kind_of("report.docx"), None);
        assert_eq!(archive_kind_of("zip"), None);
    }

    #[test]
    fn archive_of_is_the_prefix_up_to_the_first_archive() {
        assert_eq!(archive_of("/u/a.zip/src"), s("/u/a.zip"));
        assert_eq!(archive_of("/u/a.zip"), s("/u/a.zip"));
        assert_eq!(archive_of("/u/a.zip/b.zip/x"), s("/u/a.zip"));
        assert_eq!(archive_of("/u/src"), None);
        assert_eq!(archive_of("/"), None);
    }

    #[test]
    fn parse_remote_same_rules_as_the_backend() {
        assert_eq!(parse_remote("sftp://m/var/www"), r("sftp", "m", "/var/www"));
        assert_eq!(parse_remote("sftp://m"), r("sftp", "m", "/"));
        assert_eq!(parse_remote("ftp://a b/x/"), r("ftp", "a b", "/x"));
        assert_eq!(parse_remote("http://x/y"), None);
        assert_eq!(parse_remote("/Users/x"), None);
        assert_eq!(parse_remote("sftp:///x"), None);
        assert_eq!(parse_remote("sftp://m/"), r("sftp", "m", "/"));
        assert_eq!(
            parse_remote("ftps://u@h:2121/a//"),
            r("ftps", "u@h:2121", "/a")
        );
        assert_eq!(parse_remote("scp://m/a/b c"), r("scp", "m", "/a/b c"));
        assert_eq!(parse_remote("SFTP://m/"), None);
        assert_eq!(parse_remote("sftp:/m/"), None);
    }

    #[test]
    fn remote_root_and_on_root() {
        assert_eq!(remote_root("sftp://m/var/www"), s("sftp://m/"));
        assert_eq!(remote_root("sftp://m"), s("sftp://m/"));
        assert_eq!(remote_root("ftp://u@h:2121/x"), s("ftp://u@h:2121/"));
        assert_eq!(remote_root("/Users/x"), None);
        assert_eq!(on_root("ftp://m/", "sftp://m/var/www"), "ftp://m/var/www");
        assert_eq!(on_root("sftp://m/", "sftp://m"), "sftp://m/");
        assert_eq!(on_root("sftp://m/", "sftp://m/a/"), "sftp://m/a");
    }

    #[test]
    fn parent_on_a_server_up_to_the_root_then_none() {
        assert_eq!(parent_location("sftp://m/var/www"), s("sftp://m/var"));
        assert_eq!(parent_location("sftp://m/var"), s("sftp://m/"));
        assert_eq!(parent_location("sftp://m/var/"), s("sftp://m/"));
        assert_eq!(parent_location("sftp://m/"), None);
        assert_eq!(parent_location("sftp://m"), None);
        assert_eq!(parent_location("sftp://m/a//b"), s("sftp://m/a"));
        assert_eq!(parent_location("sftp://m//a"), s("sftp://m/"));
        assert_eq!(parent_location(SEARCH_LOCATION), None);
        assert_eq!(join_location("sftp://m/", "x"), "sftp://m/x");
        assert_eq!(join_location("sftp://m/var", "x"), "sftp://m/var/x");
        assert_eq!(last_component("sftp://m/var/x"), "x");
        assert_eq!(last_component("sftp://m/"), "");
    }

    #[test]
    fn is_remote_is_any_scheme() {
        assert!(is_remote("sftp://m/"));
        assert!(is_remote("smb://h/s"));
        assert!(!is_remote("/a://b"));
        assert!(!is_remote("1x://y"));
    }

    #[test]
    fn home_display_shortens_only_an_exact_prefix() {
        assert_eq!(home_display("/Users/x/D/a", "/Users/x"), "~/D/a");
        assert_eq!(home_display("/Users/x", "/Users/x"), "~");
        assert_eq!(home_display("/Users/xy/a", "/Users/x"), "/Users/xy/a");
        assert_eq!(home_display("/Volumes/M/a", "/Users/x"), "/Volumes/M/a");
        assert_eq!(home_display("/a", ""), "/a");
    }
}
